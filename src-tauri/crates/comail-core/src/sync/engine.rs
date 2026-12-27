//! Per-account sync actors. The main actor's IMAP connection runs a cycle
//! loop of only the cheap, latency-sensitive work: drain commands, then run
//! per-folder new-mail checks and flag/expunge reconciliation. Everything heavy runs on its own connections in parallel:
//! first-time header backfills and historical extension on the dedicated
//! history connection (`run_history_backfill`), and bulk body downloads on a
//! pool of up to BODY_POOL_CONNS connections (`run_backfill_pool`). Cycles
//! therefore finish in seconds and the actor is back in IDLE almost
//! immediately, so new mail keeps arriving fast even during a huge backfill.
//!
//! On servers that support it the actor waits in IMAP IDLE between cycles, so
//! new inbox mail wakes it within seconds; the full 60s cycle still runs as a
//! correctness backstop. Servers without IDLE fall back to a short poll. Either
//! way Sync Now interrupts the wait immediately. Body reads and all queued
//! mutations route directly to independent workers with their own connections.

use crate::accounts::credentials::Slot;
use crate::config::Paths;
use crate::db::Db;
use crate::db::repo::{self, folders::Folder, messages::NewMessage};
use crate::error::{CoreError, Result};
use crate::events::{CoreEvent, EventBus, SyncProgress};
use crate::imap::{self, FetchedHeader, ImapCredentials, Session};
use crate::models::*;
use crate::oauth::tokens::TokenProvider;
use crate::queue;
use rusqlite::OptionalExtension;
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot};

#[cfg(test)]
#[path = "header_sync_tests.rs"]
mod header_sync_tests;

const BACKFILL_DAYS: i64 = 90;
const HEADER_CHUNK: usize = 200;
/// Priority reads stay small so opening one thread never monopolizes the
/// dedicated reader connection.
const PRIORITY_BODY_FETCH_CHUNK: usize = 25;
/// Background selective reads are grouped into one multi-UID FETCH whenever
/// their MIME section layouts match. A large UID batch removes the per-message
/// network round trip and permits hundreds of small messages per second on a
/// fast server.
const BODY_FETCH_CHUNK: usize = 200;
/// Bound one selective response independently of message count. Two workers at
/// this ceiling use modest memory while still allowing high-throughput bursts.
const MAX_SELECTIVE_BATCH_BYTES: u64 = 8 * 1024 * 1024;
const MAX_MICROSOFT_BATCH_BYTES: u64 = 4 * 1024 * 1024;
/// Concurrent IMAP connections dedicated to bulk body backfill. Together with
/// the sync actor, reader, history and mutation workers that's BODY_POOL_CONNS + 4
/// connections per account, well under common server caps (Gmail allows 15).
const BODY_POOL_CONNS: usize = 2;
const HISTORY_CHUNK: u32 = 500;
const CYCLE_SECS: u64 = 60;
/// Poll cadence when the server does not support IDLE (near-real-time push).
const IDLE_FALLBACK_SECS: u64 = 20;
/// Re-issue IDLE at least this often (RFC 2177 recommends < 29 min) to keep the
/// connection alive through NAT/firewall idle timeouts.
const IDLE_MAX_SECS: u64 = 300;
const FLAG_WINDOW: i64 = 1000; // maximum cached messages per reconciliation pass

#[derive(Debug, Clone, Copy)]
struct InboxBaseline {
    uid_validity: Option<i64>,
    /// UIDs below this value existed at the first successful INBOX SELECT and
    /// are launch catch-up. UIDs at/above it arrived while Comail was running.
    first_live_uid: u32,
}

#[derive(Debug)]
pub enum SyncCmd {
    SyncNow {
        complete: Option<oneshot::Sender<std::result::Result<(), String>>>,
    },
    FetchBody {
        message_id: i64,
    },
    RunActions,
    Shutdown,
}

#[derive(Clone)]
pub struct AccountHandle {
    pub account_id: i64,
    tx: mpsc::UnboundedSender<SyncCmd>,
    /// Separate channel + connection for on-demand body reads so opening a
    /// message never waits behind a long bulk-sync cycle on the main actor.
    body_tx: mpsc::UnboundedSender<PriorityFetchCmd>,
    action_tx: mpsc::UnboundedSender<()>,
    action_stop: tokio::sync::watch::Sender<bool>,
}

#[derive(Debug)]
enum PriorityFetchCmd {
    Body(i64),
    ComposeSource {
        message_id: i64,
        forward: bool,
        complete: oneshot::Sender<Result<()>>,
    },
    Attachment {
        attachment_id: i64,
        complete: oneshot::Sender<std::result::Result<Vec<u8>, String>>,
    },
    CreateArchiveFolder {
        name: String,
        complete: oneshot::Sender<Result<()>>,
    },
}

impl AccountHandle {
    pub fn send(&self, cmd: SyncCmd) {
        // Mutation nudges never wait for the sync actor or its Inbox pass.
        match cmd {
            SyncCmd::FetchBody { message_id } => {
                let _ = self.body_tx.send(PriorityFetchCmd::Body(message_id));
            }
            SyncCmd::RunActions => {
                let _ = self.action_tx.send(());
            }
            SyncCmd::Shutdown => {
                self.action_stop.send_replace(true);
                let _ = self.tx.send(SyncCmd::Shutdown);
            }
            other => {
                // Reauth/credential changes wake the actor with SyncNow; the
                // mutation worker paused on auth needs the same signal.
                if matches!(other, SyncCmd::SyncNow { .. }) {
                    let _ = self.action_tx.send(());
                }
                let _ = self.tx.send(other);
            }
        }
    }

    pub fn sync_now(&self) -> oneshot::Receiver<std::result::Result<(), String>> {
        let (tx, rx) = oneshot::channel();
        let _ = self.tx.send(SyncCmd::SyncNow { complete: Some(tx) });
        rx
    }

    pub async fn prepare_compose_source(&self, message_id: i64, forward: bool) -> Result<()> {
        let (complete, result) = oneshot::channel();
        self.body_tx
            .send(PriorityFetchCmd::ComposeSource {
                message_id,
                forward,
                complete,
            })
            .map_err(|_| CoreError::Other("message reader stopped".into()))?;
        tokio::time::timeout(imap::ATTACHMENT_TIMEOUT, result)
            .await
            .map_err(|_| CoreError::Imap("original message request timed out".into()))?
            .map_err(|_| CoreError::Other("message reader stopped".into()))?
    }

    pub async fn fetch_attachment(&self, attachment_id: i64) -> Result<Vec<u8>> {
        let (tx, rx) = oneshot::channel();
        self.body_tx
            .send(PriorityFetchCmd::Attachment {
                attachment_id,
                complete: tx,
            })
            .map_err(|_| CoreError::Other("attachment reader stopped".into()))?;
        tokio::time::timeout(
            imap::ATTACHMENT_TIMEOUT + std::time::Duration::from_secs(10),
            rx,
        )
        .await
        .map_err(|_| CoreError::Imap("attachment request timed out".into()))?
        .map_err(|_| CoreError::Other("attachment reader stopped".into()))?
        .map_err(CoreError::Other)
    }

    /// Create an Archive folder called `name` on the server and record it.
    pub async fn create_archive_folder(&self, name: String) -> Result<()> {
        let (complete, result) = oneshot::channel();
        self.body_tx
            .send(PriorityFetchCmd::CreateArchiveFolder { name, complete })
            .map_err(|_| CoreError::Other("message reader stopped".into()))?;
        tokio::time::timeout(imap::ATTACHMENT_TIMEOUT, result)
            .await
            .map_err(|_| CoreError::Imap("creating the Archive folder timed out".into()))?
            .map_err(|_| CoreError::Other("message reader stopped".into()))?
    }
}

#[derive(Clone)]
pub struct SyncCtx {
    pub db: Db,
    pub bus: EventBus,
    pub paths: Arc<Paths>,
    pub tokens: TokenProvider,
    pub send_fence: Option<Arc<dyn crate::queue::SendFence>>,
    /// On a server that announces mail: when each account's inbox had last been
    /// looked at before this start (see [`crate::announce`]).
    pub last_checked: Option<Arc<std::collections::HashMap<i64, i64>>>,
}

pub(crate) fn spawn_account(
    tasks: &crate::tasks::Tasks,
    ctx: SyncCtx,
    config: AccountConfig,
) -> AccountHandle {
    let (tx, rx) = mpsc::unbounded_channel();
    let (body_tx, body_rx) = mpsc::unbounded_channel();
    let (pool_tx, pool_rx) = mpsc::unbounded_channel();
    let (hist_tx, hist_rx) = mpsc::unbounded_channel();
    let (action_tx, action_rx) = mpsc::unbounded_channel();
    let (action_stop, action_stopped) = tokio::sync::watch::channel(false);
    let action_lease = mutation_lease(&ctx.paths, config.id, action_stop.clone());
    // Sends mail, so it may finish what it is doing when the Core stops.
    tasks.spawn_finishing(run_mutation_worker(
        ctx.clone(),
        config.clone(),
        action_rx,
        action_stopped,
        action_lease,
    ));
    let handle = AccountHandle {
        account_id: config.id,
        tx,
        body_tx,
        action_tx,
        action_stop,
    };
    tasks.spawn(run_actor(
        ctx.clone(),
        config.clone(),
        rx,
        pool_tx.clone(),
        hist_tx,
    ));
    tasks.spawn(run_body_fetcher(ctx.clone(), config.clone(), body_rx));
    tasks.spawn(run_backfill_pool(ctx.clone(), config.clone(), pool_rx));
    tasks.spawn(run_history_backfill(ctx, config, hist_rx, pool_tx));
    handle
}

#[cfg(test)]
mod mutation_worker_tests {
    use super::*;

    #[tokio::test]
    async fn recovery_poll_retries_failed_writes_before_scanning_inflight_only_queue() {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::for_tests(root.path());
        let db = Db::open(&paths.db_file()).unwrap();
        let id = db
            .write(|conn| {
                crate::db::testutil::seed_account(conn);
                let id = repo::actions::enqueue(
                    conn,
                    1,
                    crate::trash::KIND,
                    None,
                    None,
                    &serde_json::json!({"remoteAttempted": true}),
                    None,
                )?;
                assert!(repo::actions::try_claim(conn, id)?);
                conn.execute_batch(
                    "CREATE TRIGGER fail_recovery BEFORE UPDATE OF state ON pending_actions
                 WHEN OLD.state = 'inflight' AND NEW.state = 'pending'
                 BEGIN SELECT RAISE(ABORT, 'injected transient persistence failure'); END;",
                )?;
                Ok(id)
            })
            .await
            .unwrap();
        let mut poll = MutationQueuePoll::new();
        assert!(
            !db.read(|conn| repo::actions::has_due(conn, 1, now_ms()))
                .await
                .unwrap()
        );
        // Initial/replacement acquisition must recover before its empty due scan.
        assert!(poll.has_due(&db, 1).await.is_err());
        assert!(poll.recovery_needed);
        assert!(poll.has_due(&db, 1).await.is_err());
        db.write(|conn| {
            conn.execute_batch("DROP TRIGGER fail_recovery;")?;
            Ok(())
        })
        .await
        .unwrap();
        assert!(poll.has_due(&db, 1).await.unwrap());
        assert!(!poll.recovery_needed);
        db.write(move |conn| {
            assert!(repo::actions::try_claim(conn, id)?);
            Ok(())
        })
        .await
        .unwrap();
        // Ordinary idle polling must not repeatedly issue recovery writes.
        assert!(!poll.has_due(&db, 1).await.unwrap());
        // A settled remote command whose outcome failed to persist rearms
        // recovery; no external nudge or already-pending row is required.
        poll.slice_finished();
        assert!(poll.has_due(&db, 1).await.unwrap());
        assert!(!poll.recovery_needed);
        let row = db
            .read(move |conn| Ok(repo::actions::get(conn, id)?.unwrap()))
            .await
            .unwrap();
        assert_eq!(row.state, "pending");
        assert_eq!(row.payload["remoteAttempted"], true);
    }

    #[tokio::test]
    async fn mutation_nudges_and_shutdown_do_not_wait_for_sync() {
        let (tx, mut sync_rx) = mpsc::unbounded_channel();
        let (body_tx, _body_rx) = mpsc::unbounded_channel();
        let (action_tx, mut action_rx) = mpsc::unbounded_channel();
        let (action_stop, stopped) = tokio::sync::watch::channel(false);
        let handle = AccountHandle {
            account_id: 1,
            tx,
            body_tx,
            action_tx,
            action_stop,
        };
        handle.send(SyncCmd::RunActions);
        assert!(sync_rx.try_recv().is_err());
        assert_eq!(action_rx.try_recv(), Ok(()));
        handle.send(SyncCmd::Shutdown);
        assert!(*stopped.borrow());
        assert!(matches!(sync_rx.try_recv(), Ok(SyncCmd::Shutdown)));
    }

    #[tokio::test]
    async fn sync_now_wakes_paused_mutation_worker() {
        let (tx, _sync_rx) = mpsc::unbounded_channel();
        let (body_tx, _body_rx) = mpsc::unbounded_channel();
        let (action_tx, mut action_rx) = mpsc::unbounded_channel();
        let (action_stop, _stopped) = tokio::sync::watch::channel(false);
        let handle = AccountHandle {
            account_id: 1,
            tx,
            body_tx,
            action_tx,
            action_stop,
        };
        // Reauth sends SyncNow; a worker paused on auth waits only for a nudge.
        handle.send(SyncCmd::SyncNow { complete: None });
        assert_eq!(action_rx.try_recv(), Ok(()));
    }

    #[tokio::test]
    async fn relink_requires_same_folder_unique_idle_row() {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::for_tests(root.path());
        let db = Db::open(&paths.db_file()).unwrap();
        db.write(|conn| {
            crate::db::testutil::seed_account(conn);
            let (thread_id, id) = crate::db::testutil::seed_message(conn, "a@test.dev", "s", false);
            conn.execute("UPDATE messages SET uid = NULL WHERE id = ?1", [id])?;
            let row =
                |conn: &rusqlite::Connection| repo::messages::get_row(conn, id).map(|r| r.unwrap());
            let mid = "mid-".to_string() + &thread_id.to_string();
            let existing = row(conn)?;
            let folder = existing.folder_id.unwrap();
            assert!(relink_allowed(conn, 1, &mid, &existing, folder)?);
            // Different folder than the row's own: never relink.
            assert!(!relink_allowed(conn, 1, &mid, &existing, folder + 1)?);
            // Active mutation blocks relink.
            let action = repo::actions::enqueue(
                conn,
                1,
                "star",
                Some(id),
                Some(thread_id),
                &serde_json::json!({}),
                None,
            )?;
            assert!(!relink_allowed(conn, 1, &mid, &existing, folder)?);
            conn.execute(
                "UPDATE pending_actions SET state = 'done' WHERE id = ?1",
                [action],
            )?;
            assert!(relink_allowed(conn, 1, &mid, &existing, folder)?);
            // Ambiguous Message-ID blocks relink.
            conn.execute(
                "INSERT INTO messages (thread_id, account_id, folder_id, uid, message_id, subject,
                 from_addr, date, is_read, is_automated, is_draft, is_outgoing)
                 VALUES (?1, 1, ?2, 999, ?3, 's', 'a@test.dev', 1, 0, 0, 0, 0)",
                rusqlite::params![thread_id, folder, mid],
            )?;
            assert!(!relink_allowed(conn, 1, &mid, &existing, folder)?);
            // A row that already has a UID is never relinked.
            let mut with_uid = existing;
            with_uid.uid = Some(5);
            conn.execute("DELETE FROM messages WHERE uid = 999", [])?;
            assert!(!relink_allowed(conn, 1, &mid, &with_uid, folder)?);
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn store_headers_adopts_uidless_trash_rows() {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::for_tests(root.path());
        let db = Db::open(&paths.db_file()).unwrap();
        let ctx = SyncCtx {
            db: db.clone(),
            bus: EventBus::new(),
            paths: Arc::new(paths),
            tokens: TokenProvider::new(),
            send_fence: None,
            last_checked: None,
        };
        let (canonical_msg, other_msg) = db
            .write(|conn| {
                crate::db::testutil::seed_account(conn);
                conn.execute(
                    "INSERT INTO folders (id, account_id, imap_name, role) VALUES (2,1,'Trash','trash')",
                    [],
                )?;
                conn.execute(
                    "INSERT INTO folders (id, account_id, imap_name, role) VALUES (3,1,'Zz Trash','trash')",
                    [],
                )?;
                let mut ids = Vec::new();
                for (folder, mid) in [(2, "canon@test.dev"), (3, "other@test.dev")] {
                    let (_, id) = crate::db::testutil::seed_message(conn, "a@test.dev", mid, false);
                    conn.execute(
                        "UPDATE messages SET folder_id = ?2, uid = NULL, internal_date=1000, size=50, message_id = ?3 WHERE id = ?1",
                        rusqlite::params![id, folder, mid],
                    )?;
                    ids.push(id);
                }
                conn.execute("UPDATE messages SET gm_msgid='123' WHERE id=?1", [ids[0]])?;
                Ok((ids[0], ids[1]))
            })
            .await
            .unwrap();
        let config = db
            .read(|conn| Ok(repo::accounts::get_config(conn, 1)?.unwrap()))
            .await
            .unwrap();
        for (folder_id, mid) in [(2, "canon@test.dev"), (3, "other@test.dev")] {
            let folder = db
                .read(move |conn| Ok(repo::folders::get(conn, folder_id)?.unwrap()))
                .await
                .unwrap();
            let header = FetchedHeader {
                uid: 7,
                flags: Default::default(),
                internal_date_ms: Some(1_000),
                gm_msgid: Some("123".into()),
                gm_thrid: None,
                size: Some(50),
                header_bytes: format!(
                    "Message-ID: <{mid}>\r\nFrom: a@test.dev\r\nReply-To: helpdesk@test.dev\r\nSubject: s\r\nDate: Mon, 1 Jan 2024 00:00:00 +0000\r\n\r\n"
                )
                .into_bytes(),
                has_attachments: false,
                mime_plan: None,
            };
            store_headers(&ctx, &config, &folder, vec![header], None)
                .await
                .unwrap();
        }
        let uids = db
            .read(move |conn| {
                Ok((
                    repo::messages::get_row(conn, canonical_msg)?.unwrap().uid,
                    repo::messages::get_row(conn, other_msg)?.unwrap().uid,
                ))
            })
            .await
            .unwrap();
        assert_eq!(uids.0, Some(7), "canonical Trash adopts fetched identities");
        db.read(move |conn| {
            let row = repo::messages::get_row(conn, canonical_msg)?.unwrap();
            assert_eq!(row.gm_msgid.as_deref(), Some("123"));
            let detail = repo::messages::detail(conn, canonical_msg)?;
            assert_eq!(detail.reply_to.unwrap()[0].email, "helpdesk@test.dev");
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!(uids.1, None, "the old cache has no stable identity");
        db.read(move |conn| {
            let replacement = repo::messages::by_folder_uid(conn, 3, 7)?.unwrap();
            assert_ne!(replacement.id, other_msg);
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn store_headers_does_not_guess_header_identity_across_trash_chunks() {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::for_tests(root.path());
        let db = Db::open(&paths.db_file()).unwrap();
        let ctx = SyncCtx {
            db: db.clone(),
            bus: EventBus::new(),
            paths: Arc::new(paths),
            tokens: TokenProvider::new(),
            send_fence: None,
            last_checked: None,
        };
        let id = db.write(|conn| {
            crate::db::testutil::seed_account(conn);
            conn.execute("INSERT INTO folders(id,account_id,imap_name,role) VALUES(2,1,'Trash','trash')", [])?;
            let (_, id) = crate::db::testutil::seed_message(conn, "a@test.dev", "ambiguous", false);
            conn.execute("UPDATE messages SET folder_id=2,uid=NULL,message_id='duplicate@test.dev' WHERE id=?1", [id])?;
            Ok(id)
        }).await.unwrap();
        let (config, folder) = db
            .read(|conn| {
                Ok((
                    repo::accounts::get_config(conn, 1)?.unwrap(),
                    repo::folders::get(conn, 2)?.unwrap(),
                ))
            })
            .await
            .unwrap();
        // Separate calls model duplicates arriving in different fetch chunks.
        for uid in [7, 8] {
            let header = FetchedHeader {
                uid,
                flags: Default::default(),
                internal_date_ms: Some(1_000),
                gm_msgid: None,
                gm_thrid: None,
                size: Some(42),
                header_bytes: b"Message-ID: <duplicate@test.dev>\r\nFrom: a@test.dev\r\nSubject: ambiguous\r\n\r\n".to_vec(),
                has_attachments: false,
                mime_plan: None,
            };
            store_headers(&ctx, &config, &folder, vec![header], None)
                .await
                .unwrap();
            let row = db
                .read(move |conn| Ok(repo::messages::get_row(conn, id)?.unwrap()))
                .await
                .unwrap();
            assert_eq!(
                row.uid, None,
                "Header-only Trash adoption needs a complete listing"
            );
        }
    }

    #[tokio::test]
    async fn replacement_stops_old_worker_but_waits_for_inflight_lease() {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::for_tests(root.path());
        let (old_stop, old_stopped) = tokio::sync::watch::channel(false);
        let old = mutation_lease(&paths, 1, old_stop);
        let inflight = old.inner.lock().await;
        let (new_stop, _) = tokio::sync::watch::channel(false);
        let new = mutation_lease(&paths, 1, new_stop);
        assert!(*old_stopped.borrow());
        assert!(Arc::ptr_eq(&old.inner, &new.inner));
        assert!(new.inner.try_lock().is_err());
        drop(inflight);
        assert!(new.inner.try_lock().is_ok());
        let (other_stop, _) = tokio::sync::watch::channel(false);
        let other = mutation_lease(&paths, 2, other_stop);
        assert!(!Arc::ptr_eq(&new.inner, &other.inner));
        drop(old);
        assert!(
            mutation_workers()
                .lock()
                .unwrap()
                .contains_key(&(paths.db_file(), 1))
        );
        drop(new);
        assert!(
            !mutation_workers()
                .lock()
                .unwrap()
                .contains_key(&(paths.db_file(), 1))
        );
        drop(other);
        assert!(
            !mutation_workers()
                .lock()
                .unwrap()
                .contains_key(&(paths.db_file(), 2))
        );
    }
}

// A replacement actor must wait for its predecessor's remote command to settle.
// The registry is keyed by database path too, so independent Core instances do
// not serialize unrelated accounts with the same numeric ID.
struct MutationLease {
    inner: Arc<tokio::sync::Mutex<()>>,
    key: (std::path::PathBuf, i64),
}

type MutationWorkers = std::collections::HashMap<
    (std::path::PathBuf, i64),
    (
        std::sync::Weak<tokio::sync::Mutex<()>>,
        tokio::sync::watch::Sender<bool>,
    ),
>;

fn mutation_workers() -> &'static std::sync::Mutex<MutationWorkers> {
    static WORKERS: std::sync::OnceLock<std::sync::Mutex<MutationWorkers>> =
        std::sync::OnceLock::new();
    WORKERS.get_or_init(Default::default)
}

impl Drop for MutationLease {
    fn drop(&mut self) {
        let mut workers = mutation_workers().lock().unwrap();
        if Arc::strong_count(&self.inner) == 1
            && workers
                .get(&self.key)
                .is_some_and(|(weak, _)| weak.ptr_eq(&Arc::downgrade(&self.inner)))
        {
            workers.remove(&self.key);
        }
    }
}

fn mutation_lease(
    paths: &Paths,
    account_id: i64,
    stop: tokio::sync::watch::Sender<bool>,
) -> MutationLease {
    let mut workers = mutation_workers().lock().unwrap();
    workers.retain(|_, (lease, _)| lease.strong_count() > 0);
    let key = (paths.db_file(), account_id);
    let lease = if let Some((previous, previous_stop)) = workers.get(&key) {
        previous_stop.send_replace(true);
        previous.upgrade().unwrap_or_default()
    } else {
        Arc::default()
    };
    workers.insert(key.clone(), (Arc::downgrade(&lease), stop));
    MutationLease { inner: lease, key }
}

struct MutationQueuePoll {
    recovery_needed: bool,
}

impl MutationQueuePoll {
    fn new() -> Self {
        Self {
            recovery_needed: true,
        }
    }

    fn slice_finished(&mut self) {
        self.recovery_needed = true;
    }

    // Only call while holding the worker lease, with no remote command active.
    async fn has_due(&mut self, db: &Db, account_id: i64) -> Result<bool> {
        if self.recovery_needed {
            db.write(move |conn| repo::actions::recover_account_inflight(conn, account_id))
                .await?;
            // A failed write leaves this armed for the next durable poll.
            self.recovery_needed = false;
        }
        db.read(move |conn| repo::actions::has_due(conn, account_id, now_ms()))
            .await
    }
}

/// Owns all IMAP/SMTP mutations, independently of Inbox discovery and reads.
/// Polling the durable queue handles future undo windows/retries even if a
/// nudge is lost. Never select/cancel execute_due: its remote command and local
/// outcome must settle before shutdown or a replacement takes the lease.
async fn run_mutation_worker(
    ctx: SyncCtx,
    config: AccountConfig,
    mut rx: mpsc::UnboundedReceiver<()>,
    mut stopped: tokio::sync::watch::Receiver<bool>,
    lease: MutationLease,
) {
    let _guard = tokio::select! {
        guard = lease.inner.lock() => guard,
        _ = stopped.changed() => return,
    };
    let account_id = config.id;
    let mut session = None;
    let mut retry_at = tokio::time::Instant::now();
    let mut backoff = 1;
    let mut immediate = true;
    // After an auth rejection, retrying cannot succeed until credentials change;
    // like the sync actor, wait for an external nudge instead of polling.
    let mut auth_blocked = false;
    let mut queue_poll = MutationQueuePoll::new();
    loop {
        if *stopped.borrow() || rx.is_closed() {
            break;
        }
        if !immediate {
            tokio::select! {
                _ = stopped.changed() => break,
                nudge = rx.recv() => {
                    if nudge.is_none() { break; }
                    if auth_blocked {
                        auth_blocked = false;
                        retry_at = tokio::time::Instant::now();
                        backoff = 1;
                    }
                },
                _ = tokio::time::sleep(std::time::Duration::from_secs(1)) => {},
            }
        }
        // Collapse repeated nudges; stopping is independent of queue length.
        while rx.try_recv().is_ok() {}
        if *stopped.borrow() || rx.is_closed() {
            break;
        }
        immediate = false;
        match queue_poll.has_due(&ctx.db, account_id).await {
            Ok(true) => {}
            Ok(false) => continue,
            Err(error) => {
                tracing::warn!(account_id, %error, "mutation queue poll failed");
                continue;
            }
        }
        if session.is_none() {
            // Even an empty/paused incoming mailbox can have a working SMTP
            // server. Check the send queue before connecting or waiting on IMAP.
            let sent = queue::execute_slice(&ctx, &config, None).await;
            match sent {
                Ok(slice) => {
                    if slice.processed > 0 {
                        queue_poll.slice_finished();
                        immediate = slice.due_remaining;
                    }
                    if !slice.due_remaining {
                        continue;
                    }
                }
                Err(error) => {
                    queue_poll.slice_finished();
                    tracing::warn!(account_id, %error, "SMTP queue processing failed");
                    continue;
                }
            }
            if auth_blocked || tokio::time::Instant::now() < retry_at {
                continue;
            }
            match connect(&ctx, &config).await {
                Ok(value) => {
                    session = Some(value);
                    backoff = 1;
                }
                Err(error) => {
                    tracing::warn!(account_id, %error, "mutation worker connect failed");
                    if matches!(error, CoreError::NeedsReauth | CoreError::Auth(_)) {
                        // Only the first rejection publishes state; repeats
                        // would flap against the sync actor's own status.
                        if !auth_blocked {
                            set_state(&ctx, account_id, "needs_reauth").await;
                        }
                        auth_blocked = true;
                        continue;
                    }
                    retry_at =
                        tokio::time::Instant::now() + std::time::Duration::from_secs(backoff);
                    backoff = (backoff * 2).min(60);
                    continue;
                }
            }
        }
        if *stopped.borrow() || rx.is_closed() {
            break;
        }
        let outcome = queue::execute_due(&ctx, &config, session.as_mut().unwrap()).await;
        // Persistence may fail after the remote command settled. Recover before
        // the next due scan, even when only invisible inflight rows remain.
        queue_poll.slice_finished();
        match outcome {
            Ok(result) => immediate = result.due_remaining,
            Err(error) => {
                tracing::warn!(account_id, %error, "mutation slice failed; reconnecting");
                // Do not send LOGOUT on an uncertain protocol stream.
                session.take();
                retry_at = tokio::time::Instant::now() + std::time::Duration::from_secs(1);
                if matches!(error, CoreError::NeedsReauth | CoreError::Auth(_)) {
                    set_state(&ctx, account_id, "needs_reauth").await;
                    auth_blocked = true;
                }
            }
        }
        tokio::task::yield_now().await;
    }
    if let Some(session) = session {
        imap::logout(session).await;
    }
}

/// Dedicated reader connection. Owns its own IMAP session and services only
/// on-demand single-message body fetches (user opened a thread). Kept separate
/// from `run_actor` so reading an email is instant even while the main actor is
/// busy with a long initial backfill. Connects lazily and reconnects on error.
async fn run_body_fetcher(
    ctx: SyncCtx,
    config: AccountConfig,
    mut rx: mpsc::UnboundedReceiver<PriorityFetchCmd>,
) {
    let account_id = config.id;
    let mut session: Option<Session> = None;
    let mut deferred = std::collections::VecDeque::new();
    loop {
        let command = match deferred.pop_front() {
            Some(command) => command,
            None => match rx.recv().await {
                Some(command) => command,
                None => break,
            },
        };
        let first = match command {
            PriorityFetchCmd::ComposeSource {
                message_id,
                forward,
                complete,
            } => {
                let result = async {
                    if session.is_none() {
                        session = Some(connect(&ctx, &config).await?);
                    }
                    let s = session.as_mut().expect("connected message reader");
                    if forward {
                        fetch_one_body(&ctx, &config, s, message_id).await
                    } else {
                        fetch_reply_to(&ctx, &config, s, message_id).await
                    }
                }
                .await;
                if result.is_err() {
                    session.take();
                }
                let _ = complete.send(result);
                continue;
            }
            PriorityFetchCmd::Attachment {
                attachment_id,
                complete,
            } => {
                let mut result = Err(CoreError::Other("attachment fetch did not run".into()));
                for _ in 0..2 {
                    if session.is_none() {
                        match connect(&ctx, &config).await {
                            Ok(value) => session = Some(value),
                            Err(error) => {
                                result = Err(error);
                                break;
                            }
                        }
                    }
                    match fetch_attachment_bytes(&ctx, session.as_mut().unwrap(), attachment_id)
                        .await
                    {
                        Ok(bytes) => {
                            result = Ok(bytes);
                            break;
                        }
                        Err(error) => {
                            result = Err(error);
                            if let Some(value) = session.take() {
                                imap::logout(value).await;
                            }
                        }
                    }
                }
                let _ = complete.send(result.map_err(|error| error.to_string()));
                continue;
            }
            PriorityFetchCmd::CreateArchiveFolder { name, complete } => {
                // Retry once on a fresh connection, as servers close idle ones.
                // A repeated CREATE is safe: an existing folder counts as made.
                let mut result = Err(CoreError::Other("folder creation did not run".into()));
                for _ in 0..2 {
                    if session.is_none() {
                        match connect(&ctx, &config).await {
                            Ok(value) => session = Some(value),
                            Err(error) => {
                                result = Err(error);
                                break;
                            }
                        }
                    }
                    let s = session.as_mut().expect("connected message reader");
                    result = create_archive_folder(&ctx, &config, s, &name).await;
                    if result.is_ok() {
                        break;
                    }
                    session.take();
                }
                let _ = complete.send(result);
                continue;
            }
            PriorityFetchCmd::Body(first) => first,
        };
        // Coalesce every request already queued (plus a brief window for the
        // rest of a thread's messages to land) into ONE batch, so opening a
        // thread pulls all its bodies in a single FETCH round-trip instead of
        // one per message. Opening a single message just fetches that one.
        let mut ids = vec![first];
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        while let Ok(command) = rx.try_recv() {
            match command {
                PriorityFetchCmd::Body(id) if ids.len() < PRIORITY_BODY_FETCH_CHUNK => ids.push(id),
                other => deferred.push_back(other),
            }
        }
        ids.sort_unstable();
        ids.dedup();

        // Try the reused session first; if it's gone stale (servers close idle
        // connections), the fetch fails, so drop it and retry once on a fresh
        // connection. Without the retry the skeleton would hang forever: the
        // requests were already consumed from the channel, and nothing
        // re-nudges them until the user reopens the thread.
        let requests = match ctx
            .db
            .read(move |conn| {
                let mut requests = Vec::new();
                for id in ids {
                    if let Some(row) =
                        current_body_row(conn, id)?.filter(|r| r.body_state == "fetching")
                    {
                        requests.push((id, row));
                    }
                }
                Ok(requests)
            })
            .await
        {
            Ok(requests) => requests,
            Err(error) => {
                tracing::warn!(account_id, %error, "could not load requested mail");
                continue;
            }
        };
        if requests.is_empty() {
            continue;
        }
        for attempt in 0..2 {
            if session.is_none() {
                match connect(&ctx, &config).await {
                    Ok(s) => session = Some(s),
                    Err(e) => {
                        tracing::warn!(account_id, error = %e, "body fetcher: connect failed");
                        break;
                    }
                }
            }
            let Some(s) = session.as_mut() else { break };
            match fetch_bodies_batch(&ctx, &config, s, &requests).await {
                Ok(()) => break,
                Err(e) => {
                    tracing::warn!(
                        account_id, attempt, error = %e,
                        "body fetcher: batch fetch failed; dropping session",
                    );
                    // The session may be broken; drop it so the retry (and any
                    // later request) reconnects.
                    if let Some(s) = session.take() {
                        imap::logout(s).await;
                    }
                }
            }
        }
        // Release unfinished requests after both attempts, including local-only
        // rows. A mailbox reset or move may already have given a row a new owner.
        release_body_requests(&ctx, requests).await;
    }
}

async fn fetch_attachment_bytes(
    ctx: &SyncCtx,
    session: &mut Session,
    attachment_id: i64,
) -> Result<Vec<u8>> {
    let (message_id, section, mut planned) = ctx
        .db
        .read(move |conn| {
            let (message_id, section, json) = conn.query_row(
                "SELECT a.message_id, a.imap_section, m.mime_plan_json
                 FROM attachments a JOIN messages m ON m.id = a.message_id WHERE a.id = ?1",
                rusqlite::params![attachment_id],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                    ))
                },
            )?;
            let planned =
                crate::mime::MimePlan::cached_attachment(json.as_deref(), section.as_deref());
            Ok((message_id, section, planned))
        })
        .await?;
    let section = section.ok_or_else(|| CoreError::NotFound("attachment IMAP section".into()))?;
    let message = ctx
        .db
        .read(move |conn| repo::messages::get_row(conn, message_id))
        .await?
        .ok_or_else(|| CoreError::NotFound(format!("message {message_id}")))?;
    let (folder_id, uid) = message
        .folder_id
        .zip(message.uid)
        .ok_or_else(|| CoreError::NotFound("remote attachment location".into()))?;
    let folder = ctx
        .db
        .read(move |conn| repo::folders::get(conn, folder_id))
        .await?
        .ok_or_else(|| CoreError::NotFound(format!("folder {folder_id}")))?;
    select_folder_for_remote_read(ctx, session, &folder).await?;
    if !remote_location_is_current(ctx, message_id, (&folder).into(), uid).await? {
        return Err(CoreError::NotFound(
            "remote attachment location changed while fetching".into(),
        ));
    }
    let fetched = imap::fetch_attachment_section(session, uid as u32, &section)
        .await?
        .ok_or_else(|| CoreError::NotFound(format!("attachment section {section}")))?;
    if planned.is_none()
        && crate::mime::attachment_transfer_encoding(&fetched.mime_header).is_none()
    {
        planned = imap::fetch_mime_plans_batch(session, &[uid as u32])
            .await?
            .into_iter()
            .find(|item| i64::from(item.uid) == uid)
            .and_then(|item| item.plan.into_attachment(&section));
    }
    if !remote_location_is_current(ctx, message_id, (&folder).into(), uid).await? {
        return Err(CoreError::NotFound(
            "attachment location changed during download".into(),
        ));
    }
    crate::mime::decode_fetched_attachment(&fetched.mime_header, &fetched.body, planned.as_ref())
}

/// Fetch bodies for a set of messages, grouping by folder so each folder's UIDs
/// go out in a single batched FETCH. Idempotent: already-cached messages are
/// skipped, so a retry after a partial failure only refetches what's missing.
async fn fetch_bodies_batch(
    ctx: &SyncCtx,
    config: &AccountConfig,
    session: &mut Session,
    requests: &[(i64, CurrentBodyRow)],
) -> Result<()> {
    let mut by_folder = std::collections::HashMap::new();
    for (id, row) in requests {
        if let (Some(fid), Some(validity), Some(uid)) = (row.folder_id, row.uid_validity, row.uid) {
            by_folder
                .entry((fid, validity))
                .or_insert_with(Vec::new)
                .push((uid as u32, *id));
        }
    }

    for ((folder_id, validity), mut items) in by_folder {
        let folder = ctx
            .db
            .read(move |conn| repo::folders::get(conn, folder_id))
            .await?;
        let Some(folder) = folder.filter(|f| f.uidvalidity == Some(validity)) else {
            continue;
        };
        select_folder_for_remote_read(ctx, session, &folder).await?;
        items.sort_unstable_by_key(|(uid, _)| *uid);
        for (uid, message_id) in items {
            let guard = SelectivePersistGuard::Priority((&folder).into());
            let current = ctx
                .db
                .read(move |conn| {
                    Ok(current_body_row(conn, message_id)?
                        .is_some_and(|row| can_persist_selective_content(&row, guard, uid)))
                })
                .await?;
            if !current {
                continue;
            }
            if let Err(e) =
                fetch_selective_content(ctx, config, session, message_id, &folder, uid).await
            {
                tracing::warn!(message_id, error = %e, "priority content fetch failed; releasing");
                record_content_failure(ctx, guard, message_id, i64::from(uid), &e).await;
                return Err(e);
            }
        }
    }
    Ok(())
}

async fn release_body_requests(ctx: &SyncCtx, requests: Vec<(i64, CurrentBodyRow)>) {
    let _ = ctx
        .db
        .write(move |conn| {
            let tx = conn.transaction()?;
            for (id, expected) in requests {
                tx.execute(
                    "UPDATE messages SET body_state='none'
                 WHERE id=?1 AND body_state='fetching' AND folder_id IS ?2 AND uid IS ?3
                 AND (SELECT uidvalidity FROM folders WHERE id=messages.folder_id) IS ?4",
                    (id, expected.folder_id, expected.uid, expected.uid_validity),
                )?;
            }
            tx.commit()?;
            Ok(())
        })
        .await;
}

/// Select a folder only while its persisted UID namespace still matches the
/// server. A mismatch invalidates every saved UID in that folder, so clear the
/// map before allowing any later read to retry.
async fn select_folder_for_remote_read(
    ctx: &SyncCtx,
    session: &mut Session,
    folder: &Folder,
) -> Result<()> {
    let selected = imap::select(session, &folder.imap_name).await?;
    if selected.uid_validity.is_none() {
        return Err(CoreError::Imap("server omitted mailbox UIDVALIDITY".into()));
    }
    if selected.uid_validity != folder.uidvalidity {
        let folder_id = folder.id;
        let folder_name = folder.imap_name.clone();
        let expected_uidvalidity = folder.uidvalidity;
        let remote_uidvalidity = selected.uid_validity;
        let remote_uidnext = selected.uid_next;
        ctx.db
            .write(move |conn| {
                let tx = conn.transaction()?;
                let current = repo::folders::get(&tx, folder_id)?;
                if current.as_ref().is_some_and(|current| {
                    current.imap_name == folder_name && current.uidvalidity == expected_uidvalidity
                }) {
                    repo::folders::reset_uid_mappings(&tx, folder_id)?;
                    repo::folders::set_uid_state(
                        &tx,
                        folder_id,
                        remote_uidvalidity,
                        remote_uidnext,
                        None,
                    )?;
                }
                tx.commit()?;
                Ok(())
            })
            .await?;
        return Err(CoreError::Imap(format!(
            "folder UIDVALIDITY changed before remote read: expected {:?}, selected {:?}",
            folder.uidvalidity, selected.uid_validity
        )));
    }

    let folder_id = folder.id;
    let folder_name = folder.imap_name.clone();
    let uidvalidity = folder.uidvalidity;
    let still_current = ctx
        .db
        .read(move |conn| {
            Ok(repo::folders::get(conn, folder_id)?.is_some_and(|current| {
                current.imap_name == folder_name && current.uidvalidity == uidvalidity
            }))
        })
        .await?;
    if !still_current {
        return Err(CoreError::NotFound(
            "folder changed while selecting remote mailbox".into(),
        ));
    }
    Ok(())
}

async fn remote_location_is_current(
    ctx: &SyncCtx,
    message_id: i64,
    epoch: FolderEpoch,
    uid: i64,
) -> Result<bool> {
    ctx.db
        .read(move |conn| {
            Ok(current_body_row(conn, message_id)?
                .is_some_and(|current| matches_location(&current, epoch, uid)))
        })
        .await
}

async fn imap_credentials(ctx: &SyncCtx, config: &AccountConfig) -> Result<ImapCredentials> {
    match config.auth_kind {
        AuthKind::Password => {
            let password = ctx
                .tokens
                .credentials()
                .load_async(config.id, Slot::Password)
                .await?;
            Ok(ImapCredentials::Password {
                user: config.username.clone(),
                password,
            })
        }
        AuthKind::Oauth2 => {
            let token = ctx.tokens.access_token(config.id, config.provider).await?;
            Ok(ImapCredentials::XOAuth2 {
                user: config.username.clone(),
                access_token: token,
            })
        }
    }
}

async fn run_actor(
    ctx: SyncCtx,
    config: AccountConfig,
    mut rx: mpsc::UnboundedReceiver<SyncCmd>,
    pool_tx: mpsc::UnboundedSender<()>,
    hist_tx: mpsc::UnboundedSender<()>,
) {
    let account_id = config.id;
    tracing::debug!(account_id, "sync actor started");
    let mut session: Option<Session> = None;
    // Whether the current connection supports IMAP IDLE (push). Re-probed on
    // every reconnect; `None` until the first successful connect.
    let mut supports_idle: Option<bool> = None;
    let mut backoff_secs: u64 = 1;
    let mut cycle: u64 = 0;
    let mut inbox_baseline: Option<InboxBaseline> = None;
    let mut sync_waiters: Vec<oneshot::Sender<std::result::Result<(), String>>> = Vec::new();
    // When the next cycle is due; only read by the waits below (any wake-up
    // from a wait runs a cycle immediately).
    let mut cycle_due;

    loop {
        // 1. Ensure a connection.
        if session.is_none() {
            match connect(&ctx, &config).await {
                Ok(mut s) => {
                    // Probe IDLE support once per connection; on error assume
                    // no push and fall back to polling.
                    supports_idle = Some(imap::supports_idle(&mut s).await.unwrap_or(false));
                    tracing::info!(
                        account_id,
                        idle = supports_idle == Some(true),
                        "receive: connected; IDLE push {}",
                        if supports_idle == Some(true) {
                            "enabled"
                        } else {
                            "unavailable, polling"
                        },
                    );
                    session = Some(s);
                    backoff_secs = 1;
                    ctx.bus.emit(CoreEvent::NetworkState { online: true });
                    set_state(&ctx, account_id, "syncing").await;
                }
                Err(e @ (CoreError::NeedsReauth | CoreError::Auth(_))) => {
                    tracing::warn!(
                        account_id,
                        imap_host = %config.imap_host,
                        error = %e,
                        "imap connect rejected at auth; marking needs_reauth"
                    );
                    set_state(&ctx, account_id, "needs_reauth").await;
                    // Wait for an external nudge before retrying auth.
                    match rx.recv().await {
                        None | Some(SyncCmd::Shutdown) => return,
                        Some(SyncCmd::SyncNow { complete }) => {
                            if let Some(complete) = complete {
                                sync_waiters.push(complete);
                            }
                            continue;
                        }
                        Some(_) => continue,
                    }
                }
                Err(e) => {
                    tracing::warn!(account_id, "imap connect failed: {e}");
                    ctx.bus.emit(CoreEvent::NetworkState { online: false });
                    set_state(&ctx, account_id, "offline").await;
                    // Backoff, but wake early on commands.
                    let wait = std::time::Duration::from_secs(backoff_secs);
                    backoff_secs = (backoff_secs * 2).min(300);
                    match tokio::time::timeout(wait, rx.recv()).await {
                        Ok(None) | Ok(Some(SyncCmd::Shutdown)) => return,
                        Ok(Some(SyncCmd::SyncNow { complete })) => {
                            if let Some(complete) = complete {
                                sync_waiters.push(complete);
                            }
                            continue;
                        }
                        _ => continue,
                    }
                }
            }
        }
        // Coalesce every command that arrived while connecting or while the
        // previous cycle was running. All Sync Now callers share the next
        // foreground Inbox pass instead of queuing duplicate full cycles.
        while let Ok(command) = rx.try_recv() {
            match command {
                SyncCmd::SyncNow { complete } => {
                    if let Some(complete) = complete {
                        sync_waiters.push(complete);
                    }
                }
                SyncCmd::Shutdown => {
                    if let Some(session) = session.take() {
                        imap::logout(session).await;
                    }
                    return;
                }
                SyncCmd::RunActions => {}
                // AccountHandle routes these to the dedicated reader; keep the
                // arm defensive for direct/internal senders.
                SyncCmd::FetchBody { .. } => {}
            }
        }
        let mut s = session.take().unwrap();

        // 2. Run one cycle; on IMAP errors drop the session and reconnect.
        // Bulk body downloads run on the backfill pool's own connections, so a
        // cycle is only folder/header/flag work and stays short.
        tracing::debug!(account_id, cycle, "sync cycle start");
        set_state(&ctx, account_id, "syncing").await;
        let foreground_only = !sync_waiters.is_empty();
        let cycle_result = run_cycle(
            &ctx,
            &config,
            &mut s,
            cycle,
            &hist_tx,
            &mut inbox_baseline,
            foreground_only,
        )
        .await;
        tracing::debug!(
            account_id,
            cycle,
            ok = cycle_result.is_ok(),
            "sync cycle end"
        );
        // Pacing for the next cycle; also applies after errors so a flaky
        // server isn't hammered.
        cycle_due = tokio::time::Instant::now() + std::time::Duration::from_secs(CYCLE_SECS);
        let mut rerun_immediately = false;
        match cycle_result {
            Ok(sync_remaining) => {
                session = Some(s);
                cycle += 1;
                // Historical content is explicitly background work. It may
                // continue for hours without keeping the foreground account
                // state (and the top-bar spinner) stuck on syncing.
                let (done, total) = ctx
                    .db
                    .read(move |conn| repo::messages::body_progress(conn, account_id))
                    .await
                    .unwrap_or((0, 0));
                if done < total {
                    let _ = pool_tx.send(());
                }
                set_state(&ctx, account_id, "idle").await;
                ctx.bus.emit(CoreEvent::SyncProgress(SyncProgress {
                    account_id,
                    folder: String::new(),
                    phase: "idle".into(),
                    done,
                    total,
                }));
                if sync_remaining {
                    // Finish Inbox catch-up or the remaining foreground pass.
                    rerun_immediately = true;
                }
                for waiter in sync_waiters.drain(..) {
                    let _ = waiter.send(Ok(()));
                }
            }
            Err(CoreError::NeedsReauth) | Err(CoreError::Auth(_)) => {
                imap::logout(s).await;
                set_state(&ctx, account_id, "needs_reauth").await;
                for waiter in sync_waiters.drain(..) {
                    let _ = waiter.send(Err("authentication required".into()));
                }
            }
            Err(e) => {
                tracing::warn!(account_id, "sync cycle error: {e}");
                imap::logout(s).await;
                ctx.bus.emit(CoreEvent::NetworkState { online: false });
                set_state(&ctx, account_id, "offline").await;
                let message = e.to_string();
                for waiter in sync_waiters.drain(..) {
                    let _ = waiter.send(Err(message.clone()));
                }
            }
        }

        if rerun_immediately {
            continue;
        }

        // 3. Wait for new mail (IDLE), the next cycle, or an immediate command.
        // The backfill pool drains bodies on its own connections, so the actor
        // is free to IDLE even while thousands of bodies are still downloading.
        let use_idle = supports_idle == Some(true) && session.is_some();

        if use_idle {
            // After a cycle the selected mailbox may be sent/drafts/etc, and
            // IDLE needs a selected mailbox, so re-SELECT the inbox first. v1
            // pushes on the inbox only; other folders arrive via the full cycle.
            let inbox = ctx
                .db
                .read(move |conn| repo::folders::by_role(conn, account_id, roles::INBOX))
                .await;
            match inbox {
                Ok(Some(inbox)) => {
                    let mut s = session.take().unwrap();
                    match imap::select(&mut s, &inbox.imap_name).await {
                        Ok(_) => {
                            // Cap IDLE at the next full cycle so the 60s
                            // correctness backstop is preserved (a message that
                            // slipped in just before IDLE started is still
                            // caught by the timed-out cycle), clamped to
                            // IDLE_MAX_SECS as an upper safety bound.
                            let max = cycle_due
                                .saturating_duration_since(tokio::time::Instant::now())
                                .min(std::time::Duration::from_secs(IDLE_MAX_SECS))
                                .max(std::time::Duration::from_secs(1));
                            tracing::info!(
                                account_id,
                                max_secs = max.as_secs(),
                                "receive: waiting in IDLE for new mail",
                            );
                            match imap::idle_wait(s, &mut rx, max).await {
                                Ok((s, outcome)) => {
                                    session = Some(s);
                                    match outcome {
                                        // New mail pushed by the server: fall
                                        // through, next iteration syncs now.
                                        imap::IdleOutcome::Activity => {
                                            tracing::info!(
                                                account_id,
                                                "receive: IDLE signaled activity, syncing now",
                                            );
                                        }
                                        // Backstop timeout or a sync/action
                                        // nudge: next iteration runs a cycle.
                                        imap::IdleOutcome::Timeout
                                        | imap::IdleOutcome::Command(SyncCmd::RunActions) => {}
                                        imap::IdleOutcome::Command(SyncCmd::SyncNow {
                                            complete,
                                        }) => {
                                            if let Some(complete) = complete {
                                                sync_waiters.push(complete);
                                            }
                                        }
                                        imap::IdleOutcome::Command(SyncCmd::FetchBody {
                                            message_id,
                                        }) => {
                                            if let Some(ref mut s) = session
                                                && let Err(e) =
                                                    fetch_one_body(&ctx, &config, s, message_id)
                                                        .await
                                            {
                                                tracing::warn!("priority body fetch failed: {e}");
                                            }
                                        }
                                        imap::IdleOutcome::Command(SyncCmd::Shutdown)
                                        | imap::IdleOutcome::ChannelClosed => {
                                            if let Some(s) = session.take() {
                                                imap::logout(s).await;
                                            }
                                            return;
                                        }
                                    }
                                }
                                Err(e) => {
                                    // Session was consumed by idle_wait; drop
                                    // IDLE state and reconnect next iteration.
                                    tracing::warn!(account_id, "idle failed: {e}");
                                    supports_idle = None;
                                    ctx.bus.emit(CoreEvent::NetworkState { online: false });
                                }
                            }
                        }
                        Err(e) => {
                            tracing::warn!(account_id, "select inbox for idle failed: {e}");
                            imap::logout(s).await;
                            supports_idle = None;
                        }
                    }
                }
                _ => {
                    // No inbox row yet (first onboarding): short wait, then run
                    // a full cycle so the inbox lands promptly.
                    match tokio::time::timeout(
                        std::time::Duration::from_secs(IDLE_FALLBACK_SECS),
                        rx.recv(),
                    )
                    .await
                    {
                        Ok(None) | Ok(Some(SyncCmd::Shutdown)) => {
                            if let Some(s) = session.take() {
                                imap::logout(s).await;
                            }
                            return;
                        }
                        _ => {}
                    }
                }
            }
        } else {
            // Poll path: server without IDLE (or no live session). Non-IDLE
            // servers poll every IDLE_FALLBACK_SECS; on that timer firing we
            // force a full cycle so the shorter poll actually detects new mail.
            let fallback = supports_idle == Some(false);
            let mut deadline = if fallback {
                tokio::time::Instant::now() + std::time::Duration::from_secs(IDLE_FALLBACK_SECS)
            } else {
                cycle_due
            };
            loop {
                match tokio::time::timeout_at(deadline, rx.recv()).await {
                    Err(_) => {
                        // Timer fired: next iteration runs a full cycle.
                        break;
                    }
                    Ok(None) | Ok(Some(SyncCmd::Shutdown)) => {
                        if let Some(s) = session.take() {
                            imap::logout(s).await;
                        }
                        return;
                    }
                    Ok(Some(SyncCmd::SyncNow { complete })) => {
                        if let Some(complete) = complete {
                            sync_waiters.push(complete);
                        }
                        break;
                    }
                    Ok(Some(SyncCmd::RunActions)) => {
                        // Public handles route mutations to their own worker.
                        continue;
                    }
                    Ok(Some(SyncCmd::FetchBody { message_id })) => {
                        if let Some(ref mut s) = session {
                            if let Err(e) = fetch_one_body(&ctx, &config, s, message_id).await {
                                tracing::warn!("priority body fetch failed: {e}");
                                deadline = tokio::time::Instant::now();
                            }
                        } else {
                            break;
                        }
                    }
                }
            }
        }
    }
}

async fn set_state(ctx: &SyncCtx, account_id: i64, state: &str) {
    let st = state.to_string();
    let _ = ctx
        .db
        .write(move |conn| repo::accounts::set_sync_state(conn, account_id, &st))
        .await;
    ctx.bus.emit(CoreEvent::AccountState {
        account_id,
        sync_state: state.to_string(),
    });
    emit_sync_status(ctx, account_id).await;
}

/// Build the authoritative per-account foreground/background snapshot used by
/// both the event stream and `get_sync_status`. Historical work is deliberately
/// separate from the account's foreground readiness state.
pub async fn status_for_account(db: &Db, account_id: i64) -> Result<SyncStatus> {
    db.read(move |conn| {
        let account = repo::accounts::get(conn, account_id)?
            .ok_or_else(|| CoreError::NotFound(format!("account {account_id}")))?;
        let content = repo::messages::content_progress(conn, account_id)?;
        let (header_done, header_total): (i64, i64) = conn.query_row(
            "SELECT COALESCE(SUM(backfill_done), 0), COUNT(*)
             FROM folders
             WHERE account_id = ?1
               AND (?2 = 1 OR COALESCE(role, '') <> 'all')",
            rusqlite::params![account_id, (account.provider == Provider::Gmail) as i64],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let header_failed: i64 = conn.query_row(
            "SELECT COUNT(*)
             FROM sync_failures sf
             JOIN folders f ON f.id = sf.folder_id
             WHERE sf.account_id = ?1 AND sf.stage = 'header'
               AND (?2 = 1 OR COALESCE(f.role, '') <> 'all')",
            rusqlite::params![account_id, (account.provider == Provider::Gmail) as i64],
            |row| row.get(0),
        )?;
        let (indexed, index_total): (i64, i64) = conn.query_row(
            "SELECT COALESCE(SUM(embedding_state = 'done'), 0), COUNT(*)
             FROM messages
             WHERE account_id = ?1 AND body_state = 'cached'",
            rusqlite::params![account_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;

        let background = if header_done < header_total || header_failed > 0 {
            Some(SyncBackgroundProgress {
                phase: if header_failed > 0 {
                    "retrying"
                } else {
                    "headers"
                }
                .into(),
                done: header_done.max(0) as u64,
                total: header_total.max(0) as u64,
                failed: header_failed.max(0) as u64,
            })
        } else if content.done < content.total {
            Some(SyncBackgroundProgress {
                phase: if content.failed > 0 {
                    "retrying"
                } else {
                    "content"
                }
                .into(),
                done: content.done,
                total: content.total,
                failed: content.failed,
            })
        } else if indexed < index_total {
            Some(SyncBackgroundProgress {
                phase: "indexing".into(),
                done: indexed.max(0) as u64,
                total: index_total.max(0) as u64,
                failed: 0,
            })
        } else {
            None
        };

        Ok(SyncStatus {
            account_id,
            foreground_phase: if account.sync_state == "syncing" {
                "inbox".into()
            } else {
                "idle".into()
            },
            state: account.sync_state,
            background,
        })
    })
    .await
}

async fn emit_sync_status(ctx: &SyncCtx, account_id: i64) {
    if let Ok(status) = status_for_account(&ctx.db, account_id).await {
        ctx.bus.emit(CoreEvent::SyncStatus(status));
    }
}

async fn connect(ctx: &SyncCtx, config: &AccountConfig) -> Result<Session> {
    let creds = imap_credentials(ctx, config).await?;
    imap::connect_with_security(
        &config.imap_host,
        config.imap_port,
        creds,
        config.imap_security,
        config.trusted_certificate.as_deref(),
    )
    .await
}

/// One sync cycle: sync every folder's headers,
/// flags, and expunges. Bulk bodies are NOT fetched here - the backfill pool
/// downloads them concurrently on its own connections; this only nudges it.
async fn run_cycle(
    ctx: &SyncCtx,
    config: &AccountConfig,
    session: &mut Session,
    cycle: u64,
    hist_tx: &mpsc::UnboundedSender<()>,
    inbox_baseline: &mut Option<InboxBaseline>,
    foreground_only: bool,
) -> Result<bool> {
    let account_id = config.id;

    // Folder discovery: first cycle and then every ~30 cycles.
    if cycle.is_multiple_of(30) {
        discover_folders(ctx, config, session).await?;
    }

    let folders = {
        let acc = account_id;
        ctx.db
            .read(move |conn| repo::folders::list(conn, Some(acc)))
            .await?
    };

    // Sync order: inbox first, then sent/drafts, then the rest.
    let mut ordered: Vec<&Folder> = folders.iter().collect();
    ordered.sort_by_key(|f| match f.role.as_deref() {
        Some(roles::INBOX) => 0,
        Some(roles::SENT) => 1,
        Some(roles::DRAFTS) => 2,
        Some(roles::ARCHIVE) => 3,
        _ => 4,
    });

    // The latency-sensitive INBOX pass is independent of queued mutations.
    let mut inbox_forward_remaining = false;
    if let Some(inbox) = ordered
        .iter()
        .copied()
        .find(|f| f.role.as_deref() == Some(roles::INBOX))
    {
        inbox_forward_remaining = sync_folder(
            ctx,
            config,
            session,
            inbox,
            cycle > 0 && cycle.is_multiple_of(5),
            hist_tx,
            inbox_baseline,
        )
        .await?;
    }

    // Foreground readiness ends at the Inbox boundary. Queued mutations,
    // non-Inbox folders, history, and content caching are background work and
    // must never keep the top-bar spinner running for minutes.
    set_state(ctx, account_id, "idle").await;

    // A manual Sync Now resolves at the foreground Inbox boundary. Schedule a
    // normal pass immediately afterward for other folders.
    if foreground_only || inbox_forward_remaining {
        return Ok(true);
    }

    for folder in ordered {
        if folder.role.as_deref() == Some(roles::INBOX) {
            continue;
        }
        if folder.role.as_deref() == Some(roles::ALL) && config.provider != Provider::Gmail {
            continue;
        }
        // Non-inbox folders get new-mail checks every cycle but heavy
        // reconciliation (flags/expunge) only every 5th cycle.
        let heavy = cycle > 0 && cycle.is_multiple_of(5);
        if let Err(e) =
            sync_folder(ctx, config, session, folder, heavy, hist_tx, inbox_baseline).await
        {
            tracing::warn!(folder = %folder.imap_name, "folder sync failed: {e}");
            return Err(e); // connection likely broken; reconnect
        }
    }

    // GC old finished actions (keep 7 days).
    let _ = ctx
        .db
        .write(move |conn| repo::actions::gc(conn, now_ms() - 7 * 24 * 3600 * 1000))
        .await;

    Ok(false)
}

async fn discover_folders(
    ctx: &SyncCtx,
    config: &AccountConfig,
    session: &mut Session,
) -> Result<()> {
    let account_id = config.id;
    ctx.bus.emit(CoreEvent::SyncProgress(SyncProgress {
        account_id,
        folder: String::new(),
        phase: "folders".into(),
        done: 0,
        total: 0,
    }));
    let remote = imap::list_folders(session).await?;
    let caps = crate::provider::ServerCaps::from_session(session).await?;
    let behavior = crate::provider::behavior_for(config.provider, &caps);
    let trash_hints = behavior.trash_name_hints();
    ctx.db
        .write(move |conn| {
            for rf in &remote {
                let role = crate::sync::folder_map::detect_role_with_hints(rf, trash_hints);
                if !crate::sync::folder_map::should_sync(rf, role.map(|detected| detected.role)) {
                    continue;
                }
                repo::folders::upsert_detected(
                    conn,
                    account_id,
                    &rf.name,
                    rf.delimiter.as_deref(),
                    role,
                )?;
            }
            repo::folders::normalize_roles(conn, Some(account_id))?;
            crate::trash::repair_legacy_trash_intent(conn)?;
            Ok(())
        })
        .await
}

/// Create the Archive folder an account lacks, then rediscover folders: name
/// detection gives the new folder its role. It goes under the same parent as
/// Trash, Sent or Drafts, such as `INBOX.` on servers that keep every folder
/// there.
async fn create_archive_folder(
    ctx: &SyncCtx,
    config: &AccountConfig,
    session: &mut Session,
    name: &str,
) -> Result<()> {
    let account_id = config.id;
    let name = name.to_string();
    let path = ctx
        .db
        .read(move |conn| {
            let sibling = [roles::TRASH, roles::SENT, roles::DRAFTS]
                .into_iter()
                .map(|role| repo::folders::by_role(conn, account_id, role))
                .find_map(Result::transpose)
                .transpose()?;
            Ok(archive_folder_path(sibling.as_ref(), &name))
        })
        .await?;
    // CREATE fails when the folder already exists, such as after a lost reply
    // to an earlier try. Discovery tells whether the folder is there either way.
    let created = imap::create_folder(session, &path).await;
    discover_folders(ctx, config, session).await?;
    let found = ctx
        .db
        .read(move |conn| Ok(repo::folders::by_role(conn, account_id, roles::ARCHIVE)?.is_some()))
        .await?;
    match (found, created) {
        (true, _) => Ok(()),
        (false, Err(error)) => Err(error),
        (false, Ok(())) => Err(CoreError::NotFound(format!(
            "created folder {path} is not listed as an Archive folder"
        ))),
    }
}

/// The wire name for an Archive folder called `name`, next to `sibling`.
fn archive_folder_path(sibling: Option<&Folder>, name: &str) -> String {
    let parent = sibling.and_then(|folder| {
        let delimiter = folder.delimiter.as_deref().filter(|d| !d.is_empty())?;
        let (parent, _) = folder.imap_name.rsplit_once(delimiter)?;
        Some(format!("{parent}{delimiter}"))
    });
    format!("{}{}", parent.unwrap_or_default(), imap::utf7::encode(name))
}

#[cfg(test)]
mod archive_folder_tests {
    use super::archive_folder_path;
    use crate::db::repo::folders::{Folder, RoleSource};

    fn trash(imap_name: &str, delimiter: Option<&str>) -> Folder {
        Folder {
            id: 1,
            account_id: 1,
            imap_name: imap_name.into(),
            delimiter: delimiter.map(Into::into),
            role: Some("trash".into()),
            role_source: RoleSource::SpecialUse,
            uidvalidity: None,
            uidnext: None,
            highestmodseq: None,
            last_seen_uid: 0,
            backfill_cursor: None,
            backfill_done: false,
        }
    }

    #[test]
    fn archive_folder_goes_next_to_trash_in_modified_utf7() {
        // 163.com: Trash ("Deleted" in Chinese) is at the top level.
        let top = trash("&XfJSIJZk-", Some("/"));
        assert_eq!(
            archive_folder_path(Some(&top), "\u{5f52}\u{6863}"),
            "&X1JoYw-"
        );
        // Servers that keep every folder under INBOX.
        let nested = trash("INBOX.Trash", Some("."));
        assert_eq!(
            archive_folder_path(Some(&nested), "Archive"),
            "INBOX.Archive"
        );
        assert_eq!(
            archive_folder_path(Some(&nested), "L\u{1b0}u tr\u{1eef}"),
            "INBOX.L&AbA-u tr&Hu8-"
        );
        // No delimiter, or no folder to go by: the top level.
        assert_eq!(
            archive_folder_path(Some(&trash("Trash", None)), "Archive"),
            "Archive"
        );
        assert_eq!(archive_folder_path(None, "Archivo"), "Archivo");
    }
}

async fn sync_folder(
    ctx: &SyncCtx,
    config: &AccountConfig,
    session: &mut Session,
    folder: &Folder,
    heavy: bool,
    hist_tx: &mpsc::UnboundedSender<()>,
    inbox_baseline: &mut Option<InboxBaseline>,
) -> Result<bool> {
    let account_id = config.id;
    let selected = imap::select(session, &folder.imap_name).await?;
    if selected.uid_validity.is_none() {
        return Err(CoreError::Imap("server omitted mailbox UIDVALIDITY".into()));
    }
    let is_inbox = folder.role.as_deref() == Some(roles::INBOX);

    // RFC 3501 requires UIDNEXT in the SELECT reply. Coremail (163.com,
    // 126.com and many company mailboxes) leaves it out of SELECT and STATUS
    // and starts a folder's UIDs near 1.7 billion, so take it from the
    // folder's highest UID: without it both scans below start from UID 1.
    let bounds = match selected.uid_next {
        Some(_) => None,
        None => imap::uid_bounds(session, selected.exists).await?,
    };
    let uid_next = selected
        .uid_next
        .or(bounds.map(|(_, high)| i64::from(high) + 1));
    if uid_next.is_none() && selected.exists > 0 {
        tracing::warn!(
            folder_id = folder.id,
            "server gave neither UIDNEXT nor the folder's UIDs; skipping its new-mail scan"
        );
    }

    let fid = folder.id;
    let expected = folder.uidvalidity;
    let observed = selected.uid_validity;
    let next = uid_next;
    let fresh_folder = ctx
        .db
        .write(move |conn| {
            let tx = conn.transaction()?;
            let current = repo::folders::get(&tx, fid)?
                .ok_or_else(|| CoreError::NotFound("folder".into()))?;
            if current.uidvalidity != observed {
                require_epoch(&tx, fid, expected)?;
                if current.uidvalidity.is_some() || current.last_seen_uid > 0 {
                    repo::folders::reset_uid_mappings(&tx, fid)?;
                }
            }
            repo::folders::set_uid_state(&tx, fid, observed, next, None)?;
            let fresh = repo::folders::get(&tx, fid)?.unwrap();
            tx.commit()?;
            Ok(fresh)
        })
        .await?;

    if is_inbox
        && inbox_baseline
            .as_ref()
            .is_none_or(|b| b.uid_validity != observed)
    {
        *inbox_baseline = Some(InboxBaseline {
            uid_validity: observed,
            first_live_uid: next.unwrap_or(1).max(1) as u32,
        });
    }

    // Identity bookkeeping is best effort and must never abort a sync cycle.
    if fresh_folder.role.as_deref() == Some(roles::TRASH) {
        crate::trash::reconcile::reconcile_missing_trash_uids(
            ctx,
            config,
            session,
            &fresh_folder,
            &selected,
        )
        .await;
    }

    if heavy
        && let Err(error) = backfill_stable_identities(ctx, config, session, &fresh_folder).await
    {
        tracing::warn!(folder_id = folder.id, %error, "Stable identity backfill skipped");
    }

    let mut forward_remaining = false;
    if fresh_folder.backfill_cursor.is_none() {
        // Snapshot the server high-water immediately. The dedicated history
        // worker then walks downward from that point, while this actor owns all
        // later UIDs. This avoids a long initial backfill swallowing genuinely
        // live mail or leaving a gap above a date-filtered search result.
        let live_high = uid_next.unwrap_or(1).saturating_sub(1).max(0);
        let history_cursor = live_high.saturating_add(1).max(1);
        let fid = fresh_folder.id;
        write_folder_epoch(ctx, &fresh_folder, move |conn| {
            repo::folders::set_last_seen_uid(conn, fid, live_high)?;
            repo::folders::set_backfill(conn, fid, Some(history_cursor), live_high == 0)
        })
        .await?;
        let _ = hist_tx.send(());
    } else {
        // New mail since last seen UID. Without a UIDNEXT here the folder is
        // empty, or the server would not say (warned above): nothing to scan.
        let mut last_seen = fresh_folder.last_seen_uid.max(0) as u32;
        let uid_next = uid_next.unwrap_or(0);
        if (last_seen as i64) + 1 < uid_next {
            // No UID exists below the folder's lowest one, so jump a long gap
            // there instead of fetching it 200 empty UIDs at a time.
            if uid_next - 1 - i64::from(last_seen) > HEADER_CHUNK as i64 {
                let bounds = match bounds {
                    Some(bounds) => Some(bounds),
                    None => imap::uid_bounds(session, selected.exists).await?,
                };
                last_seen = skip_below_lowest(last_seen, bounds);
            }
            let range_end =
                ((last_seen as u64) + HEADER_CHUNK as u64).min((uid_next - 1).max(0) as u64) as u32;
            forward_remaining = (range_end as i64) < uid_next.saturating_sub(1);
            let uids: Vec<_> = (last_seen + 1..=range_end).collect();
            let notify_min_uid = if is_inbox {
                inbox_baseline.as_ref().map(|b| b.first_live_uid)
            } else {
                None
            };
            let missed_since = match &ctx.last_checked {
                Some(checks) if is_inbox => checks.get(&account_id).copied(),
                _ => None,
            };
            let (thread_ids, fresh, count) = fetch_and_store_headers(
                ctx,
                config,
                session,
                &fresh_folder,
                &uids,
                notify_min_uid,
                missed_since,
            )
            .await?;
            if count > 0 {
                tracing::info!(
                    account_id,
                    folder = %folder.imap_name,
                    count,
                    since_uid = last_seen,
                    "receive: new mail on server",
                );
                if !thread_ids.is_empty() {
                    ctx.bus.emit(CoreEvent::MailUpdated { thread_ids });
                }
                // MailNew drives the chime + desktop notification, so it only
                // fires for genuinely fresh arrivals: unread, incoming, recent,
                // and never during the launch catch-up cycle (notify=false).
                // New-to-the-folder UIDs that are our own sends, already read
                // on another device, or moved back into the inbox (unarchive /
                // unsnooze) refresh the list via MailUpdated above but stay
                // silent.
                if is_inbox && !fresh.is_empty() {
                    ctx.bus.emit(CoreEvent::MailNew {
                        account_id,
                        thread_ids: fresh,
                    });
                }
            }
            // The command successfully scanned the whole bounded range. Move
            // the scan watermark even when UIDs are sparse or every row was a
            // duplicate; parse failures are persisted separately for retry.
            let fid = fresh_folder.id;
            write_folder_epoch(ctx, &fresh_folder, move |conn| {
                repo::folders::set_last_seen_uid(conn, fid, range_end as i64)
            })
            .await?;
        }
        if heavy {
            reconcile_flags(ctx, session, &fresh_folder).await?;
            reconcile_expunges(
                ctx,
                session,
                &fresh_folder,
                config.provider == Provider::Gmail,
                selected.exists,
            )
            .await?;
        }
        // Historical backfill (extending the window downward) also runs on the
        // history connection; just make sure it's awake.
        if !fresh_folder.backfill_done {
            let _ = hist_tx.send(());
        }
    }
    if is_inbox && !forward_remaining && ctx.last_checked.is_some() {
        ctx.db
            .write(move |conn| crate::announce::note_checked(conn, account_id, now_ms()))
            .await?;
    }
    Ok(forward_remaining)
}

/// A bounded metadata-only pass upgrades old rows without downloading headers.
async fn backfill_stable_identities(
    ctx: &SyncCtx,
    config: &AccountConfig,
    session: &mut Session,
    folder: &Folder,
) -> Result<()> {
    let caps = session.server_caps().await?;
    let behavior = crate::provider::behavior_for(config.provider, &caps);
    if behavior.identity_fetch_items().is_empty() {
        return Ok(());
    }
    let fid = folder.id;
    let validity = folder.uidvalidity;
    let uids = ctx
        .db
        .read(move |conn| stable_uid_batch(conn, fid, validity))
        .await?;
    if uids.is_empty() {
        return Ok(());
    }
    let identities =
        imap::fetch_stable_identities(session, &imap::uid_set(&uids), behavior.as_ref()).await?;
    ctx.db
        .write(move |conn| persist_known_uid_identities(conn, fid, validity, &identities, &uids))
        .await
}

fn stable_uid_batch(
    conn: &rusqlite::Connection,
    folder_id: i64,
    validity: Option<i64>,
) -> Result<Vec<u32>> {
    let cursor: Option<i64> = conn.query_row(
        "SELECT CASE WHEN stable_identity_uidvalidity IS ?2 THEN stable_identity_cursor ELSE NULL END
         FROM folders WHERE id=?1",
        rusqlite::params![folder_id, validity], |row| row.get(0),
    )?;
    let query = |cursor: Option<i64>| -> Result<Vec<u32>> {
        let mut stmt = conn.prepare(
            "SELECT uid FROM messages WHERE folder_id=?1 AND uid IS NOT NULL
            AND gm_msgid IS NULL AND (?2 IS NULL OR uid<?2)
            AND NOT EXISTS (SELECT 1 FROM stable_identity_attempts attempted
                WHERE attempted.message_id=messages.id AND attempted.folder_id=messages.folder_id
                  AND attempted.uid=messages.uid AND attempted.uidvalidity IS ?3)
            ORDER BY uid DESC LIMIT 256",
        )?;
        Ok(stmt
            .query_map(rusqlite::params![folder_id, cursor, validity], |row| {
                row.get::<_, u32>(0)
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    };
    let batch = query(cursor)?;
    // Wrap only after scanning all lower UIDs, including rows no longer on the server.
    if batch.is_empty() && cursor.is_some() {
        query(None)
    } else {
        Ok(batch)
    }
}

fn persist_known_uid_identities(
    conn: &mut rusqlite::Connection,
    folder_id: i64,
    validity: Option<i64>,
    identities: &[crate::provider::FetchedIdentity],
    attempted: &[u32],
) -> Result<()> {
    let tx = conn.transaction()?;
    if repo::folders::get(&tx, folder_id)?.is_none_or(|folder| folder.uidvalidity != validity) {
        return Ok(());
    }
    for identity in identities {
        if let Some(row) = repo::messages::by_folder_uid(&tx, folder_id, identity.uid as i64)? {
            crate::provider::persist_identity(&tx, row.id, identity)?;
        }
    }
    // A completed FETCH is an attempt even if an expunged UID or server omitted identity.
    // Bind the stamp to the current namespace so moves and UID changes remain retryable.
    for uid in attempted {
        tx.execute(
            "INSERT INTO stable_identity_attempts(message_id,folder_id,uid,uidvalidity)
             SELECT id,folder_id,uid,?3 FROM messages WHERE folder_id=?1 AND uid=?2
             ON CONFLICT(message_id) DO UPDATE SET folder_id=excluded.folder_id,
                 uid=excluded.uid,uidvalidity=excluded.uidvalidity",
            rusqlite::params![folder_id, uid, validity],
        )?;
    }
    if let Some(cursor) = attempted.iter().min() {
        tx.execute("UPDATE folders SET stable_identity_cursor=?2,stable_identity_uidvalidity=?3 WHERE id=?1",
            rusqlite::params![folder_id, cursor, validity])?;
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod stable_identity_backfill_tests {
    use super::*;

    #[test]
    fn expunged_uid_batches_advance_persist_wrap_and_reset_on_new_validity() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stable-backfill.sqlite");
        let mut conn = rusqlite::Connection::open(&path).unwrap();
        crate::db::migrations::run(&mut conn).unwrap();
        crate::db::testutil::seed_account(&conn);
        conn.execute("UPDATE folders SET uidvalidity=9 WHERE id=1", [])
            .unwrap();
        for uid in 1..=300 {
            conn.execute(
                "INSERT INTO messages(account_id,folder_id,uid,message_id,date)
                VALUES(1,1,?1,'mid-'||?1,1000)",
                [uid],
            )
            .unwrap();
        }
        let first = stable_uid_batch(&conn, 1, Some(9)).unwrap();
        assert_eq!(first.len(), 256);
        assert_eq!((first[0], *first.last().unwrap()), (300, 45));
        // The entire attempted batch is expunged: no identities returned.
        persist_known_uid_identities(&mut conn, 1, Some(9), &[], &first).unwrap();
        drop(conn);
        let mut conn = rusqlite::Connection::open(&path).unwrap();
        let second = stable_uid_batch(&conn, 1, Some(9)).unwrap();
        assert_eq!(second.len(), 44);
        assert_eq!((second[0], *second.last().unwrap()), (44, 1));
        persist_known_uid_identities(&mut conn, 1, Some(9), &[], &second).unwrap();
        for _ in 0..3 {
            assert!(stable_uid_batch(&conn, 1, Some(9)).unwrap().is_empty());
        }
        drop(conn);
        let mut conn = rusqlite::Connection::open(&path).unwrap();
        assert!(stable_uid_batch(&conn, 1, Some(9)).unwrap().is_empty());
        // A server generation change invalidates the cursor; stale responses
        // must neither persist identities nor advance the new generation.
        persist_known_uid_identities(&mut conn, 1, Some(9), &[], &first).unwrap();
        conn.execute("UPDATE folders SET uidvalidity=10 WHERE id=1", [])
            .unwrap();
        assert_eq!(stable_uid_batch(&conn, 1, Some(10)).unwrap(), first);
        persist_known_uid_identities(&mut conn, 1, Some(9), &[], &second).unwrap();
        let stamp: (Option<i64>, Option<i64>) = conn
            .query_row(
                "SELECT stable_identity_cursor,stable_identity_uidvalidity FROM folders WHERE id=1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(stamp, (Some(45), Some(9)));
        persist_known_uid_identities(&mut conn, 1, Some(10), &[], &first).unwrap();
        assert_eq!(stable_uid_batch(&conn, 1, Some(10)).unwrap(), second);
    }

    #[test]
    fn nonyielding_identity_attempt_retries_only_after_uid_or_namespace_changes() {
        let mut conn = crate::db::testutil::conn();
        crate::db::testutil::seed_account(&conn);
        let (_, id) = crate::db::testutil::seed_message(&conn, "missing@test", "subject", false);
        conn.execute("UPDATE folders SET uidvalidity=9 WHERE id=1", [])
            .unwrap();
        conn.execute("UPDATE messages SET uid=7 WHERE id=?1", [id])
            .unwrap();
        persist_known_uid_identities(&mut conn, 1, Some(9), &[], &[7]).unwrap();
        for _ in 0..3 {
            assert!(stable_uid_batch(&conn, 1, Some(9)).unwrap().is_empty());
        }
        conn.execute("UPDATE messages SET uid=8 WHERE id=?1", [id])
            .unwrap();
        assert_eq!(stable_uid_batch(&conn, 1, Some(9)).unwrap(), vec![8]);
        persist_known_uid_identities(&mut conn, 1, Some(9), &[], &[8]).unwrap();
        assert!(stable_uid_batch(&conn, 1, Some(9)).unwrap().is_empty());
        conn.execute("UPDATE folders SET uidvalidity=10 WHERE id=1", [])
            .unwrap();
        assert_eq!(stable_uid_batch(&conn, 1, Some(10)).unwrap(), vec![8]);
        persist_known_uid_identities(&mut conn, 1, Some(9), &[], &[8]).unwrap();
        assert_eq!(stable_uid_batch(&conn, 1, Some(10)).unwrap(), vec![8]);
        persist_known_uid_identities(&mut conn, 1, Some(10), &[], &[8]).unwrap();
        assert!(stable_uid_batch(&conn, 1, Some(10)).unwrap().is_empty());
        let other = repo::folders::upsert(&conn, 1, "Other", None, None).unwrap();
        conn.execute("UPDATE folders SET uidvalidity=10 WHERE id=?1", [other])
            .unwrap();
        conn.execute(
            "UPDATE messages SET folder_id=?1 WHERE id=?2",
            rusqlite::params![other, id],
        )
        .unwrap();
        assert_eq!(stable_uid_batch(&conn, other, Some(10)).unwrap(), vec![8]);
        persist_known_uid_identities(&mut conn, other, Some(10), &[], &[8]).unwrap();
        assert!(stable_uid_batch(&conn, other, Some(10)).unwrap().is_empty());
    }

    #[test]
    fn known_uid_backfill_preserves_identity_and_checks_uidvalidity() {
        let mut conn = crate::db::testutil::conn();
        crate::db::testutil::seed_account(&conn);
        let (_, id) = crate::db::testutil::seed_message(&conn, "a@test", "subject", false);
        conn.execute("UPDATE folders SET uidvalidity=9 WHERE id=1", [])
            .unwrap();
        conn.execute("UPDATE messages SET uid=7 WHERE id=?1", [id])
            .unwrap();
        let identity = crate::provider::FetchedIdentity {
            uid: 7,
            gm_msgid: Some("123".into()),
            header_fetched: false,
            message_id: None,
            internal_date: None,
            size: None,
        };
        persist_known_uid_identities(&mut conn, 1, Some(10), std::slice::from_ref(&identity), &[])
            .unwrap();
        assert!(
            repo::messages::get_row(&conn, id)
                .unwrap()
                .unwrap()
                .gm_msgid
                .is_none()
        );
        persist_known_uid_identities(&mut conn, 1, Some(9), std::slice::from_ref(&identity), &[])
            .unwrap();
        assert_eq!(
            repo::messages::get_row(&conn, id)
                .unwrap()
                .unwrap()
                .gm_msgid
                .as_deref(),
            Some("123")
        );
        let changed = crate::provider::FetchedIdentity {
            gm_msgid: Some("456".into()),
            ..identity
        };
        persist_known_uid_identities(&mut conn, 1, Some(9), &[changed], &[]).unwrap();
        assert_eq!(
            repo::messages::get_row(&conn, id)
                .unwrap()
                .unwrap()
                .gm_msgid
                .as_deref(),
            Some("123")
        );
    }
}

/// Growing pause after repeated failures: 1 minute, doubling, at most an hour.
#[derive(Default)]
struct Backoff {
    failures: u32,
    until: Option<std::time::Instant>,
}

impl Backoff {
    const FIRST: std::time::Duration = std::time::Duration::from_secs(60);
    const MAX: std::time::Duration = std::time::Duration::from_secs(60 * 60);

    fn waiting(&self) -> bool {
        self.until
            .is_some_and(|until| std::time::Instant::now() < until)
    }

    /// Record a failure; returns how long to wait before the next try.
    fn fail(&mut self) -> std::time::Duration {
        self.failures = self.failures.saturating_add(1);
        let pause = Self::FIRST
            .saturating_mul(1 << (self.failures - 1).min(6))
            .min(Self::MAX);
        self.until = Some(std::time::Instant::now() + pause);
        pause
    }
}

#[cfg(test)]
mod backoff_tests {
    use super::Backoff;

    #[test]
    fn pauses_double_from_a_minute_up_to_an_hour() {
        let mut b = Backoff::default();
        assert!(!b.waiting());
        let secs: Vec<u64> = (0..9).map(|_| b.fail().as_secs()).collect();
        assert_eq!(secs, [60, 120, 240, 480, 960, 1920, 3600, 3600, 3600]);
        assert!(b.waiting());
    }
}

/// Dedicated header-backfill connection. Performs first-time folder backfills
/// and extends the historical window on its own IMAP session, so the sync
/// actor's cycles stay short (actions, new-mail checks, reconciliation) and it
/// can sit in IDLE - new mail keeps landing within seconds even while months
/// of history are downloading. Woken by the actor's nudges or a backstop tick;
/// exits when the account handle is dropped.
async fn run_history_backfill(
    ctx: SyncCtx,
    config: AccountConfig,
    mut rx: mpsc::UnboundedReceiver<()>,
    pool_tx: mpsc::UnboundedSender<()>,
) {
    let account_id = config.id;
    let mut session: Option<Session> = None;
    // A folder that keeps failing (an Outlook Archive whose header fetch
    // always times out) and a server that refuses to connect are retried
    // with growing pauses, not on every tick: reconnecting every minute
    // forever got an Outlook account throttled until sign-in itself failed.
    let mut folder_backoff: std::collections::HashMap<i64, Backoff> =
        std::collections::HashMap::new();
    let mut connect_backoff = Backoff::default();
    loop {
        if let Ok(None) =
            tokio::time::timeout(std::time::Duration::from_secs(CYCLE_SECS), rx.recv()).await
        {
            return; // channel closed: account removed / shutdown
        }
        while rx.try_recv().is_ok() {} // coalesce piled-up nudges
        if connect_backoff.waiting() {
            continue;
        }

        // Folders whose step failed this round wait for the next nudge/tick,
        // while the others keep going.
        let mut failed_folders = std::collections::HashSet::new();

        // Work passes: each pass advances every folder that still needs
        // headers by one step - a full (resumable) initial backfill, or one
        // HISTORY_CHUNK extension - until nothing is left or the connection
        // breaks. One step per pass keeps folders progressing evenly.
        'work: loop {
            let mut progressed = match retry_one_header_failure(&ctx, &config, &mut session).await {
                Ok(progressed) => progressed,
                Err(e) => {
                    // The retry has been pushed back; go on with the folders.
                    tracing::warn!(account_id, error = %e, "header retry failed; reconnecting");
                    session = None;
                    false
                }
            };
            let folders = match ctx
                .db
                .read(move |conn| repo::folders::list(conn, Some(account_id)))
                .await
            {
                Ok(f) => f,
                Err(_) => break,
            };
            let mut ordered: Vec<&Folder> = folders.iter().collect();
            ordered.sort_by_key(|f| match f.role.as_deref() {
                Some(roles::INBOX) => 0,
                Some(roles::SENT) => 1,
                Some(roles::DRAFTS) => 2,
                Some(roles::ARCHIVE) => 3,
                _ => 4,
            });

            for folder in ordered {
                if folder.role.as_deref() == Some(roles::ALL) && config.provider != Provider::Gmail
                {
                    continue;
                }
                if folder.backfill_cursor.is_some() && folder.backfill_done {
                    continue;
                }
                if failed_folders.contains(&folder.id)
                    || folder_backoff.get(&folder.id).is_some_and(Backoff::waiting)
                {
                    continue;
                }
                if session.is_none() {
                    match connect(&ctx, &config).await {
                        Ok(s) => {
                            session = Some(s);
                            connect_backoff = Backoff::default();
                        }
                        Err(e) => {
                            let pause = connect_backoff.fail();
                            tracing::warn!(
                                account_id,
                                error = %e,
                                retry_in_secs = pause.as_secs(),
                                "history backfill: connect failed",
                            );
                            break 'work;
                        }
                    }
                }
                let s = session.as_mut().unwrap();
                let step = async {
                    let selected = imap::select(s, &folder.imap_name).await?;
                    // Re-read: the sync actor may have advanced this folder.
                    let fid = folder.id;
                    let fresh = ctx
                        .db
                        .read(move |conn| repo::folders::get(conn, fid))
                        .await?
                        .ok_or_else(|| CoreError::NotFound("folder".into()))?;
                    if selected.uid_validity.is_none() || selected.uid_validity != fresh.uidvalidity
                    {
                        return Err(CoreError::Imap(
                            "mailbox changed before history fetch".into(),
                        ));
                    }
                    if fresh.backfill_cursor.is_none() {
                        initial_backfill(&ctx, &config, s, &fresh).await?;
                    } else if !fresh.backfill_done {
                        extend_history(&ctx, &config, s, &fresh, selected.exists).await?;
                    }
                    Ok::<(), CoreError>(())
                }
                .await;
                match step {
                    Ok(()) => {
                        progressed = true;
                        folder_backoff.remove(&folder.id);
                        // New headers mean new missing bodies.
                        let _ = pool_tx.send(());
                    }
                    Err(e) => {
                        let pause = folder_backoff.entry(folder.id).or_default().fail();
                        tracing::warn!(
                            account_id,
                            folder = %folder.imap_name,
                            error = %e,
                            retry_in_secs = pause.as_secs(),
                            "history backfill: step failed; dropping session",
                        );
                        // The stream may hold an unread response; never reuse it.
                        session = None;
                        // Retry this folder on the next nudge/tick, but don't
                        // let it hold up the rest (#101: one bad Inbox range
                        // kept every other folder from ever starting).
                        failed_folders.insert(folder.id);
                    }
                }
            }
            if !progressed {
                // Fully caught up. Don't hold an idle connection open between
                // ticks - servers reap them and the next step would fail.
                if let Some(s) = session.take() {
                    imap::logout(s).await;
                }
                break;
            }
        }
    }
}

/// Retry one header that was fetched successfully but could not be parsed or
/// persisted. The forward scan watermark is allowed to advance because this
/// durable ledger keeps the UID independently retryable.
async fn retry_one_header_failure(
    ctx: &SyncCtx,
    config: &AccountConfig,
    session: &mut Option<Session>,
) -> Result<bool> {
    let account_id = config.id;
    let failure = ctx
        .db
        .read(move |conn| {
            Ok(
                repo::sync_failures::due_headers(conn, account_id, now_ms(), 1)?
                    .into_iter()
                    .next(),
            )
        })
        .await?;
    let Some(failure) = failure else {
        return Ok(false);
    };
    let (Some(folder_id), Some(uid)) = (failure.folder_id, failure.uid) else {
        // Malformed row: drop it rather than retry it forever.
        let id = failure.id;
        ctx.db
            .write(move |conn| {
                conn.execute("DELETE FROM sync_failures WHERE id = ?1", [id])?;
                Ok(())
            })
            .await?;
        return Ok(true);
    };
    let result = retry_header(ctx, config, session, folder_id, uid).await;
    if let Err(error) = &result {
        // Push this retry back before the caller drops the session, so one
        // message that keeps failing can't hold up every later history pass.
        let detail = error.to_string();
        let failure_id = failure.id;
        let _ = ctx
            .db
            .write(move |conn| {
                let retry_at = header_retry_at(conn, folder_id, uid)?;
                if repo::sync_failures::get(conn, failure_id)?.is_some() {
                    repo::sync_failures::record_header(
                        conn,
                        folder_id,
                        uid,
                        Some(retry_at),
                        &detail,
                    )?;
                }
                Ok(())
            })
            .await;
    }
    result.map(|()| true)
}

async fn retry_header(
    ctx: &SyncCtx,
    config: &AccountConfig,
    session: &mut Option<Session>,
    folder_id: i64,
    uid: i64,
) -> Result<()> {
    let Some(folder) = ctx
        .db
        .read(move |conn| repo::folders::get(conn, folder_id))
        .await?
    else {
        // The folder is gone: nothing left to retry.
        ctx.db
            .write(move |conn| {
                repo::sync_failures::clear_header(conn, folder_id, uid)?;
                Ok(())
            })
            .await?;
        return Ok(());
    };
    if session.is_none() {
        *session = Some(connect(ctx, config).await?);
    }
    let s = session.as_mut().unwrap();
    select_folder_for_remote_read(ctx, s, &folder).await?;
    let fetched = fetch_headers_tolerant(
        ctx,
        config,
        s,
        &folder,
        &[u32::try_from(uid).map_err(|_| CoreError::Imap("invalid header retry UID".into()))?],
    )
    .await?;
    if !fetched.unreadable.is_empty() {
        return ledger_unreadable_headers(ctx, &folder, fetched.unreadable).await;
    }
    if fetched.headers.is_empty() {
        // The same selected mailbox confirmed that this UID is no longer present.
        write_folder_epoch(ctx, &folder, move |conn| {
            repo::sync_failures::clear_header(conn, folder_id, uid)?;
            Ok(())
        })
        .await?;
        return Ok(());
    }
    let (thread_ids, _) = store_headers(ctx, config, &folder, fetched.headers, None).await?;
    if !thread_ids.is_empty() {
        ctx.bus.emit(CoreEvent::MailUpdated { thread_ids });
    }
    Ok(())
}

async fn initial_backfill(
    ctx: &SyncCtx,
    config: &AccountConfig,
    session: &mut Session,
    folder: &Folder,
) -> Result<()> {
    let account_id = config.id;
    let since = chrono::Utc::now().date_naive() - chrono::Duration::days(BACKFILL_DAYS);
    let uids = imap::uid_search_since(session, since).await?;

    // Resume support: a previous run may have died partway (flaky server, app
    // quit) - skip UIDs whose headers already landed so a restart only fetches
    // what's missing instead of re-downloading the whole window every time.
    let existing: std::collections::HashSet<i64> = {
        let fid = folder.id;
        ctx.db
            .read(move |conn| repo::messages::uids_in_folder(conn, fid))
            .await?
            .into_iter()
            .map(|(_, uid)| uid)
            .collect()
    };
    let missing: Vec<u32> = uids
        .iter()
        .copied()
        .filter(|u| !existing.contains(&(*u as i64)))
        .collect();
    let total = missing.len() as u64;
    let mut done: u64 = 0;

    // Newest chunks first: the top of the inbox fills in immediately instead
    // of after the whole window has downloaded.
    for chunk in missing.chunks(HEADER_CHUNK).rev() {
        let (thread_ids, _, count) =
            fetch_and_store_headers(ctx, config, session, folder, chunk, None, None).await?;
        done += count as u64;
        if !thread_ids.is_empty() {
            // Let the UI fill in live while the backfill runs.
            ctx.bus.emit(CoreEvent::MailUpdated { thread_ids });
        }
        // Checkpoint after every chunk. Chunks run newest-first, so everything
        // from this chunk's lowest UID upward is stored; recording it as the
        // backfill cursor means a dropped connection or app restart resumes
        // from here via the incremental path (extend_history walks on down)
        // instead of restarting the whole window. Before this checkpoint
        // existed, a server that reset connections mid-backfill (Office 365
        // throttling) made every launch re-sync thousands of headers forever.
        let ck = chunk.first().copied().unwrap_or(1) as i64;
        let fid = folder.id;
        write_folder_epoch(ctx, folder, move |conn| {
            repo::folders::set_backfill(conn, fid, Some(ck), ck <= 1)
        })
        .await?;
        ctx.bus.emit(CoreEvent::SyncProgress(SyncProgress {
            account_id,
            folder: folder.imap_name.clone(),
            phase: "headers".into(),
            done,
            total,
        }));
        emit_sync_status(ctx, account_id).await;
    }

    // Record where the synced window starts, so history can extend below it.
    let min_uid = uids.first().copied().unwrap_or(1) as i64;
    let max_uid = uids.last().copied().unwrap_or(0) as i64;
    let fid = folder.id;
    write_folder_epoch(ctx, folder, move |conn| {
        repo::folders::set_backfill(conn, fid, Some(min_uid), min_uid <= 1)?;
        repo::folders::set_last_seen_uid(conn, fid, max_uid)
    })
    .await?;
    Ok(())
}

/// Replace a session whose protocol stream can't be used any more (it holds a
/// response the IMAP parser rejected) and select `folder` on the new one.
async fn reopen_folder(
    ctx: &SyncCtx,
    config: &AccountConfig,
    session: &mut Session,
    folder: &Folder,
) -> Result<()> {
    // Dropping the old session closes it; LOGOUT over it would fail anyway.
    *session = connect(ctx, config).await?;
    let selected = imap::select(session, &folder.imap_name).await?;
    if selected.uid_validity != folder.uidvalidity {
        return Err(CoreError::Imap(format!(
            "UIDVALIDITY of {} changed while reconnecting",
            folder.imap_name
        )));
    }
    Ok(())
}

/// Headers fetched by [`fetch_headers_tolerant`].
#[derive(Debug, Default)]
struct HeaderFetch {
    headers: Vec<FetchedHeader>,
    /// UIDs whose FETCH response can't be parsed even without BODYSTRUCTURE.
    unreadable: Vec<u32>,
}

impl HeaderFetch {
    fn check_completeness(&mut self, expected: &[u32]) {
        let mut missing: std::collections::BTreeSet<_> = expected.iter().copied().collect();
        // Some servers also emit unsolicited FLAGS-only FETCH responses.
        self.headers
            .retain(|h| !h.header_bytes.is_empty() && missing.remove(&h.uid));
        self.unreadable = missing.into_iter().collect();
    }
}

/// UIDs still to fetch in [`isolate_unparseable`]; `named` marks a message
/// the parser already named as rejected.
struct PendingUids {
    uids: Vec<u32>,
    named: bool,
}

/// Split `uids` after a FETCH over all of them was rejected: the message the
/// parser named goes on its own, otherwise the set is halved.
fn isolate_rejected(mut uids: Vec<u32>, rejected: Option<u32>) -> [PendingUids; 2] {
    if let Some(pos) = rejected.and_then(|uid| uids.iter().position(|u| *u == uid)) {
        let uid = uids.remove(pos);
        return [
            PendingUids { uids, named: false },
            PendingUids {
                uids: vec![uid],
                named: true,
            },
        ];
    }
    let right = uids.split_off(uids.len() / 2);
    [
        PendingUids { uids, named: false },
        PendingUids {
            uids: right,
            named: false,
        },
    ]
}

/// [`imap::fetch_headers`] that survives FETCH responses the IMAP parser
/// rejects (#101). Gmail sends some BODYSTRUCTUREs imap-proto can't read (an
/// empty `multipart/appledouble`, for one), and async-imap can't step past
/// such a response: the session is dead and fetching the same set again fails
/// the same way, forever. So this reconnects, sets the offending message
/// aside (the error names its UID when it can, otherwise the set is halved
/// until it is found), fetches the rest normally and that message without
/// BODYSTRUCTURE. Its body is then planned later, or read in full when the
/// message is opened. A message that can't be read even then is returned in
/// `unreadable` for the caller to put in the failure ledger.
async fn fetch_headers_tolerant(
    ctx: &SyncCtx,
    config: &AccountConfig,
    session: &mut Session,
    folder: &Folder,
    uids: &[u32],
) -> Result<HeaderFetch> {
    let caps = session.server_caps().await?;
    let behavior = crate::provider::behavior_for(config.provider, &caps);
    // SEARCH distinguishes live UIDs from ordinary gaps in sparse UID ranges.
    // FETCH may succeed while omitting some of those UIDs (or their headers).
    if uids.is_empty() {
        return Ok(HeaderFetch::default());
    }
    let set = imap::uid_set(uids);
    let mut batch = match imap::fetch_headers(session, &set, behavior.as_ref()).await {
        Ok(headers) => HeaderFetch {
            headers,
            unreadable: Vec::new(),
        },
        Err(error) => {
            let Some(rejected) = blamed(&error) else {
                return Err(error);
            };
            reopen_folder(ctx, config, session, folder).await?;
            let extant = imap::uid_search_in(session, &set).await?;
            let mut source = SessionHeaders {
                ctx,
                config,
                session,
                folder,
                behavior: behavior.as_ref(),
            };
            isolate_unparseable(&mut source, extant, rejected).await?
        }
    };
    batch.check_completeness(uids);
    if !batch.unreadable.is_empty() {
        batch.unreadable = imap::uid_search_in(session, &imap::uid_set(&batch.unreadable)).await?;
    }
    Ok(batch)
}

/// What [`isolate_unparseable`] needs from an IMAP session.
trait HeaderSource {
    async fn fetch(&mut self, uids: &[u32], with_structure: bool) -> Result<Vec<FetchedHeader>>;
    /// Replace the session after a rejected response.
    async fn reopen(&mut self) -> Result<()>;
}

struct SessionHeaders<'a> {
    ctx: &'a SyncCtx,
    config: &'a AccountConfig,
    session: &'a mut Session,
    folder: &'a Folder,
    behavior: &'a dyn crate::provider::MailboxBehavior,
}

impl HeaderSource for SessionHeaders<'_> {
    async fn fetch(&mut self, uids: &[u32], with_structure: bool) -> Result<Vec<FetchedHeader>> {
        let set = imap::uid_set(uids);
        if with_structure {
            imap::fetch_headers(self.session, &set, self.behavior).await
        } else {
            tracing::warn!(
                account_id = self.config.id,
                folder = %self.folder.imap_name,
                uid = %set,
                "header fetch: fetching without BODYSTRUCTURE",
            );
            imap::fetch_headers_without_structure(self.session, &set, self.behavior).await
        }
    }

    async fn reopen(&mut self) -> Result<()> {
        reopen_folder(self.ctx, self.config, self.session, self.folder).await
    }
}

/// `Some` when smaller fetches may get past `error`: a response the parser
/// rejects (with its UID when known), or a server that goes silent. Asking for
/// the same messages again would end the same way every time.
fn blamed(error: &CoreError) -> Option<Option<u32>> {
    imap::unparseable_response(error).or_else(|| imap::headers_stalled(error).then_some(None))
}

/// Every silence costs half a minute, and a server that is silent about
/// everything has no bad message to find.
const MAX_STALLS: usize = 20;

fn may_go_on(error: &CoreError, stalls: &mut usize) -> bool {
    if imap::headers_stalled(error) {
        *stalls += 1;
    }
    *stalls <= MAX_STALLS
}

/// Fetch headers for `uids` after a FETCH over them was rejected, naming
/// `rejected` when the error could. Each further rejection costs a reconnect
/// and either sets the named message aside or halves the set, so this ends
/// after at most a few reconnects per offending message.
async fn isolate_unparseable(
    source: &mut impl HeaderSource,
    uids: Vec<u32>,
    rejected: Option<u32>,
) -> Result<HeaderFetch> {
    let mut out = HeaderFetch::default();
    let mut pending: Vec<PendingUids> = isolate_rejected(uids, rejected).into();
    let mut stalls = 0;
    while let Some(PendingUids { uids, named }) = pending.pop() {
        if uids.is_empty() {
            continue;
        }
        if !named {
            let error = match source.fetch(&uids, true).await {
                Ok(headers) => {
                    out.headers.extend(headers);
                    continue;
                }
                Err(error) => error,
            };
            let Some(rejected) = blamed(&error).filter(|_| may_go_on(&error, &mut stalls)) else {
                return Err(error);
            };
            source.reopen().await?;
            if uids.len() > 1 {
                pending.extend(isolate_rejected(uids, rejected));
                continue;
            }
        }
        let [only] = uids[..] else {
            // Only single messages are ever named; halve anything else.
            pending.extend(isolate_rejected(uids, None));
            continue;
        };
        match source.fetch(&uids, false).await {
            Ok(headers) => out.headers.extend(headers),
            Err(error) if blamed(&error).is_some() && may_go_on(&error, &mut stalls) => {
                source.reopen().await?;
                out.unreadable.push(only);
            }
            Err(error) => return Err(error),
        }
    }
    out.headers.sort_by_key(|header| header.uid);
    Ok(out)
}

#[cfg(test)]
mod isolate_tests {
    use super::*;
    use std::collections::HashSet;

    /// A server whose responses for `poison` UIDs the parser rejects when
    /// they carry BODYSTRUCTURE, and for `dead` UIDs always. Like async-imap,
    /// it refuses all further use after a rejection until reopened.
    struct FakeServer {
        poison: HashSet<u32>,
        dead: HashSet<u32>,
        names_uid: bool,
        broken: bool,
        reopens: usize,
    }

    impl FakeServer {
        fn new(poison: &[u32], dead: &[u32], names_uid: bool) -> Self {
            Self {
                poison: poison.iter().copied().collect(),
                dead: dead.iter().copied().collect(),
                names_uid,
                broken: false,
                reopens: 0,
            }
        }
    }

    impl HeaderSource for FakeServer {
        async fn fetch(
            &mut self,
            uids: &[u32],
            with_structure: bool,
        ) -> Result<Vec<FetchedHeader>> {
            assert!(
                !self.broken,
                "fetch on a session that holds a rejected response"
            );
            let bad = uids.iter().find(|uid| {
                self.dead.contains(uid) || (with_structure && self.poison.contains(uid))
            });
            if let Some(uid) = bad {
                self.broken = true;
                let named = if self.names_uid {
                    format!(" for UID {uid}")
                } else {
                    String::new()
                };
                return Err(CoreError::Imap(format!(
                    "io: unparseable server response{named} (8033 bytes withheld)"
                )));
            }
            Ok(uids
                .iter()
                .map(|&uid| FetchedHeader {
                    uid,
                    flags: Default::default(),
                    gm_msgid: None,
                    gm_thrid: None,
                    internal_date_ms: None,
                    size: None,
                    header_bytes: Vec::new(),
                    has_attachments: false,
                    mime_plan: with_structure.then(Default::default),
                })
                .collect())
        }

        async fn reopen(&mut self) -> Result<()> {
            self.broken = false;
            self.reopens += 1;
            Ok(())
        }
    }

    fn without_structure(fetch: &HeaderFetch) -> Vec<u32> {
        fetch
            .headers
            .iter()
            .filter(|h| h.mime_plan.is_none())
            .map(|h| h.uid)
            .collect()
    }

    #[tokio::test]
    async fn a_named_message_is_set_aside_with_one_reconnect() {
        let uids: Vec<u32> = (1..=500).collect();
        let mut server = FakeServer::new(&[37, 400], &[], true);
        // As fetch_headers_tolerant calls it: the first FETCH named UID 37.
        let fetch = isolate_unparseable(&mut server, uids.clone(), Some(37))
            .await
            .unwrap();
        assert_eq!(
            fetch.headers.iter().map(|h| h.uid).collect::<Vec<_>>(),
            uids
        );
        assert_eq!(without_structure(&fetch), vec![37, 400]);
        assert!(fetch.unreadable.is_empty());
        // 37 was already named; finding 400 costs one more.
        assert_eq!(server.reopens, 1);
    }

    #[tokio::test]
    async fn an_unnamed_message_is_found_by_halving() {
        let uids: Vec<u32> = (1..=500).collect();
        let mut server = FakeServer::new(&[123], &[], false);
        let fetch = isolate_unparseable(&mut server, uids.clone(), None)
            .await
            .unwrap();
        assert_eq!(fetch.headers.len(), 500);
        assert_eq!(without_structure(&fetch), vec![123]);
        assert!(server.reopens <= 10, "{} reconnects", server.reopens);
    }

    #[tokio::test]
    async fn a_message_unreadable_even_without_structure_is_reported() {
        let uids: Vec<u32> = (10..20).collect();
        let mut server = FakeServer::new(&[12], &[15], true);
        let fetch = isolate_unparseable(&mut server, uids, Some(12))
            .await
            .unwrap();
        assert_eq!(fetch.unreadable, vec![15]);
        assert_eq!(fetch.headers.len(), 9);
        assert_eq!(without_structure(&fetch), vec![12]);
        assert!(!server.broken);
    }

    #[tokio::test]
    async fn other_errors_are_not_swallowed() {
        struct Offline;
        impl HeaderSource for Offline {
            async fn fetch(&mut self, _: &[u32], _: bool) -> Result<Vec<FetchedHeader>> {
                Err(CoreError::Imap("io: connection reset".into()))
            }
            async fn reopen(&mut self) -> Result<()> {
                Ok(())
            }
        }
        let error = isolate_unparseable(&mut Offline, vec![1, 2, 3], None)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("connection reset"), "{error}");
    }

    /// Goes silent when asked for `slow` or for more than `most` messages.
    struct Silent {
        slow: Option<u32>,
        most: usize,
        asked: usize,
    }

    impl HeaderSource for Silent {
        async fn fetch(&mut self, uids: &[u32], _: bool) -> Result<Vec<FetchedHeader>> {
            self.asked += 1;
            if uids.len() > self.most || self.slow.is_some_and(|uid| uids.contains(&uid)) {
                return Err(CoreError::Imap(
                    "UID FETCH headers timed out after 30s".into(),
                ));
            }
            FakeServer::new(&[], &[], false).fetch(uids, true).await
        }

        async fn reopen(&mut self) -> Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn a_message_the_server_goes_silent_on_does_not_hold_up_the_others() {
        let mut server = Silent {
            slow: Some(123),
            most: 500,
            asked: 0,
        };
        let fetch = isolate_unparseable(&mut server, (1..=500).collect(), None)
            .await
            .unwrap();
        assert_eq!(fetch.headers.len(), 499);
        assert_eq!(fetch.unreadable, vec![123]);
    }

    #[tokio::test]
    async fn a_server_silent_about_everything_is_given_up_soon() {
        let mut server = Silent {
            slow: None,
            most: 0,
            asked: 0,
        };
        let error = isolate_unparseable(&mut server, (1..=500).collect(), None)
            .await
            .unwrap_err();
        assert!(imap::headers_stalled(&error));
        assert_eq!(server.asked, MAX_STALLS + 1);
    }

    #[test]
    fn retry_delays_back_off_to_an_hour() {
        assert_eq!(content_retry_delay_ms(0), 60_000);
        assert_eq!(content_retry_delay_ms(3), 480_000);
        assert_eq!(content_retry_delay_ms(30), 3_600_000);
    }
}

/// Header retries back off like content retries: 1 min doubling to 1 h.
fn header_retry_at(conn: &rusqlite::Connection, folder_id: i64, uid: i64) -> Result<i64> {
    let attempts: i64 = conn.query_row(
        "SELECT COALESCE((SELECT attempts FROM sync_failures
                          WHERE stage = 'header' AND folder_id = ?1 AND uid = ?2), 0)",
        rusqlite::params![folder_id, uid],
        |row| row.get(0),
    )?;
    Ok(now_ms() + content_retry_delay_ms(attempts))
}

fn require_epoch(conn: &rusqlite::Connection, folder_id: i64, epoch: Option<i64>) -> Result<()> {
    if repo::folders::get(conn, folder_id)?.is_some_and(|folder| folder.uidvalidity == epoch) {
        Ok(())
    } else {
        Err(CoreError::Imap("mailbox changed during sync".into()))
    }
}

async fn write_folder_epoch<T: Send + 'static>(
    ctx: &SyncCtx,
    folder: &Folder,
    write: impl FnOnce(&rusqlite::Transaction) -> Result<T> + Send + 'static,
) -> Result<T> {
    let (id, epoch) = (folder.id, folder.uidvalidity);
    ctx.db
        .write(move |conn| {
            let tx = conn.transaction()?;
            require_epoch(&tx, id, epoch)?;
            let result = write(&tx)?;
            tx.commit()?;
            Ok(result)
        })
        .await
}

/// Put messages whose FETCH response can't be read at all in the failure
/// ledger, so the window moves past them and they're retried with back-off.
async fn ledger_unreadable_headers(ctx: &SyncCtx, folder: &Folder, uids: Vec<u32>) -> Result<()> {
    if uids.is_empty() {
        return Ok(());
    }
    let folder_id = folder.id;
    write_folder_epoch(ctx, folder, move |conn| {
        for uid in uids {
            let uid = i64::from(uid);
            let retry_at = header_retry_at(conn, folder_id, uid)?;
            repo::sync_failures::record_header(
                conn,
                folder_id,
                uid,
                Some(retry_at),
                "server response for this message can't be read",
            )?;
            tracing::warn!(
                folder_id,
                uid,
                "header fetch: message unreadable; queued for retry"
            );
        }
        Ok(())
    })
    .await
}

/// Fetch and store headers for `set` in `folder`, putting unreadable messages
/// in the failure ledger. Returns the stored threads and fresh arrivals, as
/// [`store_headers`] does.
async fn fetch_and_store_headers(
    ctx: &SyncCtx,
    config: &AccountConfig,
    session: &mut Session,
    folder: &Folder,
    uids: &[u32],
    notify_min_uid: Option<u32>,
    missed_since: Option<i64>,
) -> Result<(Vec<i64>, Vec<i64>, usize)> {
    let fetched = fetch_headers_tolerant(ctx, config, session, folder, uids).await?;
    ledger_unreadable_headers(ctx, folder, fetched.unreadable).await?;
    let headers = fetched.headers;
    let count = headers.len();
    if headers.is_empty() {
        return Ok((Vec::new(), Vec::new(), 0));
    }
    let (thread_ids, fresh) =
        store_new_headers(ctx, config, folder, headers, notify_min_uid, missed_since).await?;
    Ok((thread_ids, fresh, count))
}

/// Where the forward scan resumes: `last_seen`, or just below the folder's
/// lowest UID when that is higher.
fn skip_below_lowest(last_seen: u32, bounds: Option<(u32, u32)>) -> u32 {
    bounds.map_or(last_seen, |(low, _)| last_seen.max(low.saturating_sub(1)))
}

/// The lowest UID history still has to reach below `cursor`. An empty folder
/// has none; when a non-empty folder's bounds are unknown, walk down to 1.
fn history_floor(cursor: i64, exists: u32, bounds: Option<(u32, u32)>) -> i64 {
    match bounds {
        Some((low, _)) => i64::from(low).max(1),
        None if exists == 0 => cursor,
        None => 1,
    }
}

async fn extend_history(
    ctx: &SyncCtx,
    config: &AccountConfig,
    session: &mut Session,
    folder: &Folder,
    exists: u32,
) -> Result<()> {
    let Some(cursor) = folder.backfill_cursor else {
        return Ok(());
    };
    // History ends at the folder's lowest UID, not at UID 1: on a server whose
    // UIDs start near 1.7 billion (Coremail) the walk down would otherwise
    // take millions of empty steps.
    let floor = if cursor > 1 {
        history_floor(cursor, exists, imap::uid_bounds(session, exists).await?)
    } else {
        1
    };
    if cursor <= floor {
        let fid = folder.id;
        write_folder_epoch(ctx, folder, move |conn| {
            repo::folders::set_backfill(conn, fid, Some(1), true)
        })
        .await?;
        return Ok(());
    }
    let hi = (cursor - 1).max(1) as u32;
    let lo = hi.saturating_sub(HISTORY_CHUNK - 1).max(floor as u32);
    let uids: Vec<_> = (lo..=hi).collect();
    let (thread_ids, _, _) =
        fetch_and_store_headers(ctx, config, session, folder, &uids, None, None).await?;
    if !thread_ids.is_empty() {
        ctx.bus.emit(CoreEvent::MailUpdated { thread_ids });
    }
    let fid = folder.id;
    let new_cursor = lo as i64;
    write_folder_epoch(ctx, folder, move |conn| {
        repo::folders::set_backfill(conn, fid, Some(new_cursor), new_cursor <= floor)
    })
    .await?;
    ctx.bus.emit(CoreEvent::SyncProgress(SyncProgress {
        account_id: config.id,
        folder: folder.imap_name.clone(),
        phase: "history".into(),
        done: 0,
        total: 0,
    }));
    emit_sync_status(ctx, config.id).await;
    Ok(())
}

#[cfg(test)]
mod uid_range_tests {
    use super::{history_floor, skip_below_lowest};

    // A 163.com Inbox on 2026-12-03: 176 messages, UIDs 1694641843 to
    // 1694642958, and no UIDNEXT in SELECT or STATUS.
    const COREMAIL: Option<(u32, u32)> = Some((1_694_641_843, 1_694_642_958));

    #[test]
    fn forward_scan_skips_the_empty_uids_below_the_folder() {
        // A folder first seen empty, and a scan already walking up from 1.
        assert_eq!(skip_below_lowest(0, COREMAIL), 1_694_641_842);
        assert_eq!(skip_below_lowest(35_600, COREMAIL), 1_694_641_842);
        // Already inside the folder's range, small UIDs, unknown bounds.
        assert_eq!(skip_below_lowest(1_694_642_000, COREMAIL), 1_694_642_000);
        assert_eq!(skip_below_lowest(10, Some((1, 900))), 10);
        assert_eq!(skip_below_lowest(10, None), 10);
    }

    #[test]
    fn history_stops_at_the_lowest_uid() {
        assert_eq!(history_floor(1_694_642_959, 176, COREMAIL), 1_694_641_843);
        assert_eq!(history_floor(5_000, 4_000, Some((1, 4_999))), 1);
        // An empty folder has no history; unknown bounds keep the walk to 1.
        assert_eq!(history_floor(1_694_642_959, 0, None), 1_694_642_959);
        assert_eq!(history_floor(5_000, 12, None), 1);
    }
}

/// A message older than this never triggers the new-mail chime/notification,
/// even if it lands unread - catches UIDVALIDITY resets and server-side moves
/// replaying old mail as new-to-the-folder UIDs.
pub(crate) const CHIME_RECENT_MS: i64 = 24 * 60 * 60 * 1000;

/// Base candidacy for surfacing a freshly arrived message: unread, incoming,
/// newer than the notify watermark, and genuinely recent (so replayed old UIDs
/// from a UIDVALIDITY reset or a server-side move stay silent). This is scope-
/// agnostic on purpose - the *desktop-notification* scope (Important / all /
/// specific tabs) is applied later by the host dispatcher, which can see the
/// thread's resolved tab. Bulk/robot filtering lives in [`chime_worthy`].
fn arrival_eligible(
    notify_min_uid: Option<u32>,
    uid: u32,
    is_read: bool,
    is_outgoing: bool,
    arrival_ms: i64,
    now: i64,
) -> bool {
    notify_min_uid.is_some_and(|min_uid| uid >= min_uid)
        && !is_read
        && !is_outgoing
        && now - arrival_ms < CHIME_RECENT_MS
}

/// Whether a fresh arrival should ring the audible new-mail chime. The chime
/// stays human-only regardless of the desktop-notification scope, so a
/// newsletter/monitoring flood never rings the bell every minute.
fn chime_worthy(is_automated: bool, from_email: &str) -> bool {
    !is_automated && !crate::mime::robot_sender(from_email)
}

#[cfg(test)]
mod notification_policy_tests {
    use super::{CHIME_RECENT_MS, arrival_eligible, chime_worthy};

    fn eligible(baseline: Option<u32>, uid: u32, read: bool, outgoing: bool, age_ms: i64) -> bool {
        let now = 2 * CHIME_RECENT_MS;
        arrival_eligible(baseline, uid, read, outgoing, now - age_ms, now)
    }

    #[test]
    fn only_live_unread_incoming_mail_is_a_notification_candidate() {
        // Automated/robot senders are still candidates here - scope filtering
        // happens later in the host dispatcher, not at enqueue time.
        assert!(eligible(Some(100), 100, false, false, 1_000));
        // No baseline yet (initial catch-up), older UID, read, or outgoing all
        // disqualify, as does mail that arrived outside the recency window.
        assert!(!eligible(None, 100, false, false, 1_000));
        assert!(!eligible(Some(100), 99, false, false, 1_000));
        assert!(!eligible(Some(100), 100, true, false, 1_000));
        assert!(!eligible(Some(100), 100, false, true, 1_000));
        assert!(!eligible(Some(100), 100, false, false, CHIME_RECENT_MS));
    }

    #[test]
    fn chime_stays_human_only() {
        assert!(chime_worthy(false, "alice@example.com"));
        assert!(!chime_worthy(true, "digest@example.com"));
        assert!(!chime_worthy(false, "notifications@example.com"));
    }
}

/// Canonical Trash relinks here only with a stable provider key. Header-only
/// identities require the complete listing in `trash::reconcile` to establish
/// remote uniqueness, including duplicates spread across fetch chunks.
///
/// A UID belongs to one mailbox. Copies already filed in other mailboxes do
/// not compete for it. Within this mailbox, insufficient evidence to separate
/// two copies keeps both eligible for a fresh header download.
fn relink_allowed(
    conn: &rusqlite::Connection,
    account_id: i64,
    message_id: &str,
    existing: &repo::messages::MessageRow,
    folder_id: i64,
) -> Result<bool> {
    if repo::messages::move_location_unverified(conn, existing.id)? {
        return Ok(false);
    }
    if existing.uid.is_some() || existing.folder_id != Some(folder_id) {
        return Ok(false);
    }
    if repo::folders::is_permanent_delete_trash(conn, folder_id)?
        && !crate::provider::remote_key(existing).is_some_and(|key| key.is_stable())
    {
        return Ok(false);
    }
    let matches: i64 = conn.query_row(
        "SELECT COUNT(*) FROM messages m WHERE m.account_id=?1 AND m.message_id=?2
           AND NOT EXISTS(SELECT 1 FROM reset_message_rows r WHERE r.message_id=m.id AND r.retired=1)
           AND m.folder_id=?3
           AND NOT EXISTS(SELECT 1 FROM private_sent_snapshots s WHERE s.message_id=m.id AND s.verified=0)
           AND (?4 IS NULL OR m.gm_msgid IS NULL OR m.gm_msgid=?4)
           AND (?4 IS NOT NULL OR ((?5 IS NULL OR m.size IS NULL OR m.size=?5)
                AND (?6 IS NULL OR m.internal_date IS NULL OR m.internal_date/1000=?6)))",
        rusqlite::params![
            account_id,
            message_id,
            folder_id,
            existing.gm_msgid,
            existing.size,
            existing.internal_date.map(|ms| ms.div_euclid(1000))
        ],
        |row| row.get(0),
    )?;
    if matches != 1 {
        return Ok(false);
    }
    let active: i64 = conn.query_row(
        "SELECT COUNT(*) FROM pending_actions
         WHERE message_id = ?1 AND kind <> 'file_sent' AND state IN ('pending','inflight')",
        rusqlite::params![existing.id],
        |row| row.get(0),
    )?;
    Ok(active == 0 && !repo::actions::has_active_move_from(conn, existing.id, folder_id)?)
}

fn persist_remote_identity(
    conn: &rusqlite::Connection,
    id: i64,
    header: &FetchedHeader,
) -> Result<()> {
    let reply_to = crate::mime::parse_header_block(&header.header_bytes)
        .ok()
        .map(|parsed| serde_json::to_string(&parsed.reply_to))
        .transpose()?;
    conn.execute(
        "UPDATE messages SET gm_msgid=COALESCE(gm_msgid,?2), reply_to_json=COALESCE(?3,reply_to_json) WHERE id=?1",
        rusqlite::params![id, header.gm_msgid, reply_to],
    )?;
    Ok(())
}

/// Keep optimistic moves visible only at their intended destination. The
/// queue owns ambiguous destination matches and verifies them before adoption.
fn header_during_move(
    tx: &rusqlite::Transaction,
    row_id: Option<i64>,
    account_id: i64,
    folder_id: i64,
    validity: Option<i64>,
    uid: i64,
    identity_matches: bool,
) -> Result<bool> {
    let Some(validity) = validity else {
        return Ok(false);
    };
    let mut stmt = tx.prepare(
        "SELECT p.payload,p.state FROM pending_actions p JOIN messages m ON m.id=p.message_id
         WHERE p.account_id=?2 AND (p.message_id=?1 OR (?1 IS NULL AND m.message_id IS NULL))
         AND kind IN ('archive','unarchive','trash','spam','not_spam','move')
         AND p.state IN ('pending','inflight')",
    )?;
    for row in stmt.query_map(rusqlite::params![row_id, account_id], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })? {
        let (payload, state) = row?;
        let data: serde_json::Value = serde_json::from_str(&payload)?;
        if data["srcFolderId"].as_i64() == Some(folder_id)
            && data["srcUidValidity"].as_i64() == Some(validity)
            && data["srcUid"].as_i64() == Some(uid)
        {
            repo::sync_failures::clear_header(tx, folder_id, uid)?;
            return Ok(true);
        }
        let confirmed = data["moveCopiedUidValidity"].as_i64() == Some(validity)
            && data["moveCopiedUid"].as_i64() == Some(uid);
        // While a keyless COPY is on the wire, its COPYUID may be arriving
        // on the mutation connection. Let that receipt establish the mapping.
        let possible = (identity_matches || (row_id.is_none() && state == "inflight"))
            && !data["movePhase"].is_null()
            && data["moveTargetUidValidity"].as_i64() == Some(validity)
            && data["moveTargetUidNext"]
                .as_i64()
                .is_some_and(|floor| uid >= floor);
        if data["targetFolderId"].as_i64() == Some(folder_id) && (confirmed || possible) {
            let at = header_retry_at(tx, folder_id, uid)?;
            repo::sync_failures::record_header(
                tx,
                folder_id,
                uid,
                Some(at),
                "awaiting move confirmation",
            )?;
            return Ok(true);
        }
    }
    Ok(false)
}

/// Is `folder_id` a Gmail mailbox that only mirrors labels on the same
/// message (All Mail, or a user label, which has no role)?
fn gmail_label_alias(tx: &rusqlite::Transaction, folder_id: Option<i64>) -> Result<bool> {
    let Some(id) = folder_id else {
        return Ok(false);
    };
    Ok(repo::folders::get(tx, id)?
        .is_some_and(|f| matches!(f.role.as_deref(), None | Some(roles::ALL))))
}

/// The local row of a message Comail sent through Gmail, waiting for its Sent
/// copy. Gmail files every SMTP submission in Sent itself, so no private copy
/// is appended and `file_sent` never verifies the snapshot (#228). Only a row
/// that never held a server identity qualifies, and only when it is the sole
/// candidate and no row already holds this Gmail message.
fn gmail_local_send(
    tx: &rusqlite::Transaction,
    account_id: i64,
    folder_id: i64,
    mid: &str,
    gm_msgid: &str,
) -> Result<Option<i64>> {
    let mut stmt = tx.prepare(
        "SELECT m.id FROM messages m
         JOIN private_sent_snapshots s ON s.message_id=m.id AND s.verified=0 AND s.awaiting_uid=1
         WHERE m.account_id=?1 AND m.message_id=?2 AND m.folder_id=?3 AND m.uid IS NULL
           AND m.gm_msgid IS NULL AND m.is_outgoing=1 AND m.is_draft=0
           AND NOT EXISTS(SELECT 1 FROM pending_actions a WHERE a.message_id=m.id
                          AND a.state IN ('pending','inflight'))
           AND NOT EXISTS(SELECT 1 FROM reset_message_rows r WHERE r.message_id=m.id)
           AND NOT EXISTS(SELECT 1 FROM unverified_move_messages u WHERE u.message_id=m.id)
           AND NOT EXISTS(SELECT 1 FROM messages o WHERE o.account_id=?1 AND o.gm_msgid=?4)
         LIMIT 2",
    )?;
    let ids = stmt
        .query_map(
            rusqlite::params![account_id, mid, folder_id, gm_msgid],
            |r| r.get(0),
        )?
        .collect::<rusqlite::Result<Vec<i64>>>()?;
    Ok(match ids.as_slice() {
        [id] => Some(*id),
        _ => None,
    })
}

fn reuse_header(
    tx: &rusqlite::Transaction,
    folder: &Folder,
    gmail: bool,
    mid: &str,
    fh: &FetchedHeader,
    moved_threads: &mut Vec<i64>,
) -> Result<bool> {
    let (account_id, folder_id) = (folder.account_id, folder.id);
    if folder.role.as_deref() == Some(roles::SENT) && tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pending_actions a WHERE a.account_id=?1
            AND a.kind='file_sent' AND a.state IN ('pending','inflight')
            AND trim(json_extract(a.payload,'$.messageId'),'<>')=?2)
         AND NOT EXISTS(SELECT 1 FROM sync_failures WHERE stage='header' AND folder_id=?3 AND uid=?4)",
        rusqlite::params![account_id, mid, folder_id, fh.uid], |r| r.get::<_,bool>(0),
    )? {
        // Let a concurrent APPEND bind its own immutable bytes first. A single
        // short deferral leaves unrelated same-ID mail independently retryable.
        repo::sync_failures::record_header(tx, folder_id, fh.uid.into(), Some(now_ms()+1_000),
            "awaiting private Sent filing")?;
        return Ok(true);
    }
    if gmail
        && folder.role.as_deref() == Some(roles::SENT)
        && let Some(gm) = fh.gm_msgid.as_deref()
        && let Some(local) = gmail_local_send(tx, account_id, folder_id, mid, gm)?
    {
        repo::messages::set_uid_and_folder(tx, local, folder_id, Some(fh.uid.into()))?;
        tx.execute(
            "UPDATE messages SET gm_msgid=?2 WHERE id=?1",
            rusqlite::params![local, gm],
        )?;
        tx.execute(
            "UPDATE private_sent_snapshots SET verified=1 WHERE message_id=?1",
            [local],
        )?;
        repo::sync_failures::clear_header(tx, folder_id, fh.uid.into())?;
        return Ok(true);
    }
    let identity = imap::FetchedIdentity {
        uid: fh.uid,
        gm_msgid: fh.gm_msgid.clone(),
        header_fetched: true,
        message_id: Some(mid.to_owned()),
        internal_date: fh.internal_date_ms.map(|ms| ms.div_euclid(1000)),
        size: fh.size.map(i64::from),
    };
    for existing in repo::messages::message_id_candidates(tx, account_id, mid)? {
        let key = crate::provider::remote_key(&existing);
        let matches = key.as_ref().is_some_and(|key| identity.matches(key));
        if header_during_move(
            tx,
            Some(existing.id),
            account_id,
            folder_id,
            folder.uidvalidity,
            fh.uid.into(),
            matches,
        )? {
            return Ok(true);
        }
        // Older releases could learn the wrong provider ID from a Message-ID
        // match. Until filing establishes this private snapshot's own object,
        // an inherited ID must not bind it to a new UID or another Gmail label.
        if tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM private_sent_snapshots WHERE message_id=?1 AND verified=0)",
            [existing.id], |r| r.get::<_,bool>(0),
        )? {
            continue;
        }
        let stable = key.as_ref().is_some_and(|key| key.is_stable());
        // SMTP acceptance and Message-ID identify a local send, not a server
        // message. Private copies are bound separately using filing evidence.
        if matches && stable && relink_allowed(tx, account_id, mid, &existing, folder_id)? {
            repo::messages::set_uid_and_folder(tx, existing.id, folder_id, Some(fh.uid.into()))?;
            update_fetched_metadata(tx, existing.id, folder_id, fh)?;
            return Ok(true);
        }
        // Gmail exposes labels as mailboxes for the very same
        // provider object. A matching Gmail ID proves that alias.
        if gmail
            && stable
            && matches
            && existing.uid.is_some()
            && existing.folder_id != Some(folder_id)
        {
            // One row per Gmail message, kept in whichever mailbox synced it
            // first. Mail that lands between a cycle's INBOX pass and its All
            // Mail / label passes is stored from All Mail, and dropping the
            // INBOX copy here kept it out of the inbox for good (#189). The
            // INBOX alias wins over All Mail and user labels; Sent, Drafts,
            // Trash, Spam and Archive keep their copy.
            if folder.role.as_deref() == Some(roles::INBOX)
                && gmail_label_alias(tx, existing.folder_id)?
                && !repo::messages::move_location_unverified(tx, existing.id)?
            {
                repo::messages::set_uid_and_folder(
                    tx,
                    existing.id,
                    folder_id,
                    Some(fh.uid.into()),
                )?;
                update_fetched_metadata(tx, existing.id, folder_id, fh)?;
                if let Some(thread_id) = existing.thread_id {
                    repo::threads::recompute(tx, thread_id)?;
                    if !moved_threads.contains(&thread_id) {
                        moved_threads.push(thread_id);
                    }
                }
                return Ok(true);
            }
            repo::sync_failures::clear_header(tx, folder_id, fh.uid.into())?;
            return Ok(true);
        }
    }
    Ok(false)
}

fn update_fetched_metadata(
    tx: &rusqlite::Transaction,
    id: i64,
    folder_id: i64,
    header: &FetchedHeader,
) -> Result<()> {
    persist_remote_identity(tx, id, header)?;
    if let Some(plan) = header.mime_plan.as_ref() {
        repo::messages::set_mime_plan(tx, id, Some(plan))?;
        repo::messages::upsert_planned_attachments(tx, id, &plan.attachments)?;
    }
    repo::sync_failures::clear_header(tx, folder_id, header.uid.into())?;
    Ok(())
}

/// Returns all updated and fresh notification-eligible thread IDs.
pub(crate) async fn store_headers(
    ctx: &SyncCtx,
    config: &AccountConfig,
    folder: &Folder,
    headers: Vec<FetchedHeader>,
    notify_min_uid: Option<u32>,
) -> Result<(Vec<i64>, Vec<i64>)> {
    store_new_headers(ctx, config, folder, headers, notify_min_uid, None).await
}

/// [`store_headers`], which also announces unread mail from before
/// `notify_min_uid` when it came after `missed_since`. Such mail makes no sound
/// and is not among the fresh ones.
async fn store_new_headers(
    ctx: &SyncCtx,
    config: &AccountConfig,
    folder: &Folder,
    headers: Vec<FetchedHeader>,
    notify_min_uid: Option<u32>,
    missed_since: Option<i64>,
) -> Result<(Vec<i64>, Vec<i64>)> {
    if headers.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let account_id = config.id;
    let account_email = config.email.to_lowercase();
    let folder_id = folder.id;
    let folder_role = folder.role.clone();
    let folder = folder.clone();
    let gmail = config.provider == Provider::Gmail;

    ctx.db
        .write(move |conn| {
            let tx = conn.transaction()?;
            require_epoch(&tx, folder_id, folder.uidvalidity)?;
            let settings = repo::settings::get(&tx)?;
            let auto_labels = settings.auto_labels_enabled;
            let ai_categorize = settings.ai_categorize;
            let mut thread_ids: Vec<i64> = Vec::new();
            let mut fresh_ids: Vec<i64> = Vec::new();
            // Threads already enqueued for a desktop notification this batch, so
            // a thread that gains several messages in one fetch notifies once.
            let mut enqueued_threads: Vec<i64> = Vec::new();
            let mut inserted = 0u32;

            for fh in &headers {
                // Already have this UID?
                if let Some(existing) =
                    repo::messages::by_folder_uid(&tx, folder_id, fh.uid as i64)?
                {
                    update_fetched_metadata(&tx, existing.id, folder_id, fh)?;
                    continue;
                }

                let parsed = match crate::mime::parse_header_block(&fh.header_bytes) {
                    Ok(p) => p,
                    Err(e) => {
                        let retry_at = header_retry_at(&tx, folder_id, fh.uid as i64)?;
                        repo::sync_failures::record_header(
                            &tx,
                            folder_id,
                            fh.uid as i64,
                            Some(retry_at),
                            &e.to_string(),
                        )?;
                        tracing::warn!(
                            account_id,
                            folder_id,
                            uid = fh.uid,
                            error = %e,
                            "could not parse fetched header; queued for retry",
                        );
                        continue;
                    }
                };

                let handled = match &parsed.message_id {
                    Some(mid) => reuse_header(&tx, &folder, gmail, mid, fh, &mut thread_ids)?,
                    None => header_during_move(
                        &tx,
                        None,
                        account_id,
                        folder_id,
                        folder.uidvalidity,
                        fh.uid.into(),
                        false,
                    )?,
                };
                if handled {
                    continue;
                }

                let date_ms = sane_date_ms(parsed.date_ms, fh.internal_date_ms, now_ms());

                let from_email = parsed
                    .from
                    .as_ref()
                    .map(|a| a.email.to_lowercase())
                    .unwrap_or_default();
                let is_outgoing =
                    from_email == account_email || folder_role.as_deref() == Some(roles::SENT);

                let thread_id = crate::sync::threading::resolve_thread(
                    &tx,
                    account_id,
                    &parsed,
                    date_ms,
                    fh.gm_thrid.as_deref(),
                )?;

                let nm = NewMessage {
                    account_id,
                    folder_id,
                    uid: Some(fh.uid as i64),
                    message_id: parsed.message_id.clone(),
                    gm_msgid: fh.gm_msgid.clone(),
                    gm_thrid: fh.gm_thrid.clone(),
                    subject: parsed.subject.clone(),
                    from: parsed.from.clone(),
                    to: parsed.to.clone(),
                    cc: parsed.cc.clone(),
                    bcc: parsed.bcc.clone(),
                    date: date_ms,
                    internal_date: fh.internal_date_ms,
                    is_read: fh.flags.seen || is_outgoing,
                    is_starred: fh.flags.flagged,
                    is_draft: fh.flags.draft || folder_role.as_deref() == Some(roles::DRAFTS),
                    is_outgoing,
                    is_automated: parsed.is_automated,
                    has_attachments: fh.has_attachments,
                    size: fh.size.map(|s| s as i64),
                    snippet: String::new(),
                    references: parsed.references.clone(),
                    list_unsubscribe: parsed.list_unsubscribe.clone(),
                    list_unsubscribe_post: parsed.list_unsubscribe_post.clone(),
                    sender_addr: parsed.via.clone(),
                };
                let msg_id = repo::messages::insert(&tx, &nm, thread_id)?;
                repo::messages::set_reply_to(&tx, msg_id, &parsed.reply_to)?;
                if let Some(plan) = fh.mime_plan.as_ref() {
                    repo::messages::set_mime_plan(&tx, msg_id, Some(plan))?;
                    repo::messages::upsert_planned_attachments(&tx, msg_id, &plan.attachments)?;
                }
                let _ = repo::sync_failures::clear_header(&tx, folder_id, fh.uid as i64);
                inserted += 1;
                repo::labels::reconcile_keywords(&tx, msg_id, &fh.flags.keywords)?;
                repo::threads::recompute(&tx, thread_id)?;
                repo::search::index_message(&tx, msg_id)?;

                // Harvest contacts.
                let when = date_ms;
                if is_outgoing {
                    for a in parsed.to.iter().chain(parsed.cc.iter()) {
                        repo::contacts::harvest(&tx, account_id, a, true, when)?;
                    }
                } else if let Some(from) = &parsed.from {
                    repo::contacts::harvest(&tx, account_id, from, false, when)?;
                }

                if !thread_ids.contains(&thread_id) {
                    thread_ids.push(thread_id);
                }
                // A fresh arrival (unread + incoming + recent, past the notify
                // watermark) is a candidate for both the chime and a desktop
                // notification.
                let arrival_ms = fh.internal_date_ms.unwrap_or(date_ms);
                let live = arrival_eligible(
                    notify_min_uid,
                    fh.uid,
                    nm.is_read,
                    nm.is_outgoing,
                    arrival_ms,
                    now_ms(),
                );
                let missed = !live
                    && !nm.is_read
                    && !nm.is_outgoing
                    && crate::announce::was_missed(missed_since, arrival_ms, now_ms());
                if live || missed {
                    // Enqueue a durable outbox row (once per thread this batch).
                    // The native dispatcher consumes it after commit and applies
                    // the user's notification scope against the thread's resolved
                    // tab - so bulk mail is enqueued too and filtered there, not
                    // here. Snapshotting sender/subject now keeps delivery
                    // independent of any later frontend or hydration step.
                    if !enqueued_threads.contains(&thread_id) {
                        enqueued_threads.push(thread_id);
                        repo::notifications::enqueue(&tx, msg_id)?;
                        if missed {
                            repo::notifications::mark_missed(&tx, msg_id)?;
                        }
                    }
                    // The audible chime stays human-only regardless of scope.
                    if live
                        && chime_worthy(nm.is_automated, &from_email)
                        && !fresh_ids.contains(&thread_id)
                    {
                        tracing::info!(account_id, thread_id, "receive: chime-worthy new mail",);
                        fresh_ids.push(thread_id);
                    }
                }
            }

            // Resolve each touched thread to a single tab (rules + heuristic, or
            // mark it 'pending' for the async AI pass). Runs once per thread with
            // all its messages in place. See crate::route.
            {
                let splits = repo::splits::list(&tx)?;
                let fallback = crate::route::Fallback::from_settings(auto_labels, ai_categorize);
                for &tid in &thread_ids {
                    crate::route::route_thread_deterministic(&tx, &splits, fallback, tid)?;
                }
            }
            if inserted > 0 {
                tracing::info!(
                    account_id,
                    folder = %folder_role.as_deref().unwrap_or("?"),
                    fetched = headers.len(),
                    inserted,
                    threads = thread_ids.len(),
                    "receive: stored new message headers",
                );
            }
            tx.commit()?;
            Ok((thread_ids, fresh_ids))
        })
        .await
}

/// Keep recent mail fresh on every pass, and advance a second window through
/// older cached messages. Both windows count real UIDs, even in sparse folders.
fn flag_page(conn: &rusqlite::Connection, folder_id: i64) -> Result<(Vec<u32>, u32)> {
    let cursor: u32 = conn.query_row(
        "SELECT flag_cursor FROM folders WHERE id=?1",
        [folder_id],
        |r| r.get(0),
    )?;
    let mut stmt = conn.prepare_cached(
        "SELECT uid FROM messages WHERE folder_id=?1 AND uid>0 AND uid<?2
         ORDER BY uid DESC LIMIT ?3",
    )?;
    let mut page = |before: i64| -> Result<Vec<u32>> {
        Ok(stmt
            .query_map(rusqlite::params![folder_id, before, FLAG_WINDOW], |r| {
                r.get(0)
            })?
            .collect::<rusqlite::Result<_>>()?)
    };
    let mut uids = page(i64::from(u32::MAX) + 1)?;
    let mut next = 0;
    if uids.len() == FLAG_WINDOW as usize {
        let newest_floor = *uids.last().unwrap();
        let before = if cursor == 0 {
            newest_floor
        } else {
            cursor.min(newest_floor)
        };
        let older = page(before.into())?;
        if older.len() == FLAG_WINDOW as usize {
            next = *older.last().unwrap();
        }
        uids.extend(older);
    }
    uids.reverse();
    Ok((uids, next))
}

async fn reconcile_flags(ctx: &SyncCtx, session: &mut Session, folder: &Folder) -> Result<()> {
    let folder_id = folder.id;
    let (uids, next) = ctx.db.read(move |conn| flag_page(conn, folder_id)).await?;
    if uids.is_empty() {
        return Ok(());
    }
    let set = imap::uid_set(&uids);
    let remote_flags = if set.len() < 3000 {
        imap::fetch_flags(session, &set).await?
    } else {
        // Sparse UIDs can exceed a server's command line limit.
        let mut flags = Vec::new();
        for chunk in uids.chunks(200) {
            flags.extend(imap::fetch_flags(session, &imap::uid_set(chunk)).await?);
        }
        flags
    };
    let changed = write_folder_epoch(ctx, folder, move |tx| {
        let mut changed_threads: Vec<i64> = Vec::new();
        for (uid, flags) in &remote_flags {
            if let Some(row) = repo::messages::by_folder_uid(tx, folder_id, *uid as i64)? {
                // Local pending intent wins over remote state.
                if repo::actions::has_pending_for_message(tx, row.id)? {
                    continue;
                }
                let flags_changed = row.is_read != flags.seen || row.is_starred != flags.flagged;
                if flags_changed {
                    repo::messages::set_flags(tx, row.id, flags.seen, flags.flagged)?;
                }
                let labels_changed = repo::labels::reconcile_keywords(tx, row.id, &flags.keywords)?;
                if (flags_changed || labels_changed)
                    && let Some(tid) = row.thread_id
                {
                    repo::threads::recompute(tx, tid)?;
                    if !changed_threads.contains(&tid) {
                        changed_threads.push(tid);
                    }
                }
            }
        }
        tx.execute(
            "UPDATE folders SET flag_cursor=?2 WHERE id=?1",
            rusqlite::params![folder_id, next],
        )?;
        Ok(changed_threads)
    })
    .await?;

    if !changed.is_empty() {
        ctx.bus.emit(CoreEvent::MailUpdated {
            thread_ids: changed,
        });
    }
    Ok(())
}

/// Upgrade repair reuses the normal UID listing. Only headers missing from
/// the previously scanned window need a fetch, no matter how sparse its UIDs.
fn repair_skipped_headers(
    tx: &rusqlite::Transaction,
    folder_id: i64,
    remote: &[u32],
    local: &[(i64, i64)],
    oldest_scanned: i64,
    newest_scanned: i64,
) -> Result<()> {
    let after: Option<i64> = tx.query_row(
        "SELECT header_repair_after FROM folders WHERE id=?1",
        [folder_id],
        |r| r.get(0),
    )?;
    let Some(after) = after else { return Ok(()) };
    let stored: std::collections::HashSet<_> = local.iter().map(|(_, uid)| *uid).collect();
    // uid_search_all returns sorted UIDs.
    let mut missing = remote
        .iter()
        .map(|uid| i64::from(*uid))
        .filter(|uid| {
            *uid > after
                && *uid >= oldest_scanned
                && *uid <= newest_scanned
                && !stored.contains(uid)
        })
        .peekable();
    let mut last = after;
    for uid in missing.by_ref().take(HEADER_CHUNK) {
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sync_failures
            WHERE folder_id=?1 AND stage='header' AND uid=?2)",
            rusqlite::params![folder_id, uid],
            |r| r.get(0),
        )?;
        if !exists {
            repo::sync_failures::record_header(
                tx,
                folder_id,
                uid,
                None,
                "recovering a previously skipped header",
            )?;
        }
        last = uid;
    }
    let next = missing.peek().map(|_| last);
    tx.execute(
        "UPDATE folders SET header_repair_after=?2 WHERE id=?1",
        rusqlite::params![folder_id, next],
    )?;
    Ok(())
}

/// A partial rebuild keeps the old cache available. Only after every server
/// copy is accounted for may we retire unmatched rows left by a UID reset.
fn retire_reset_rows(
    tx: &rusqlite::Transaction,
    folder_id: i64,
    remote: &[u32],
    local: &[(i64, i64)],
    gmail: bool,
) -> Result<Vec<i64>> {
    let mut stmt = tx.prepare(
        "SELECT m.id,m.thread_id,r.require_matching_copy,
                EXISTS(SELECT 1 FROM drafts_meta WHERE in_reply_to_message_id=m.id)
         FROM reset_message_rows r JOIN messages m ON m.id=r.message_id
         WHERE r.folder_id=?1 AND r.retired=0 AND m.folder_id=?1 AND m.uid IS NULL
           AND NOT EXISTS(SELECT 1 FROM drafts_meta WHERE message_id=m.id)
           AND NOT EXISTS(SELECT 1 FROM draft_attachments WHERE draft_id=m.id)
           AND NOT EXISTS(SELECT 1 FROM private_sent_snapshots WHERE message_id=m.id)
           AND NOT EXISTS(SELECT 1 FROM pending_actions WHERE message_id=m.id
                          AND state IN ('pending','inflight','failed'))",
    )?;
    let stale = stmt
        .query_map([folder_id], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Option<i64>>(1)?,
                r.get::<_, bool>(2)?,
                r.get::<_, bool>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if stale.is_empty() {
        return Ok(Vec::new());
    }
    let complete: bool = tx.query_row(
        "SELECT backfill_done AND last_seen_uid>=?2 AND NOT EXISTS(
            SELECT 1 FROM sync_failures WHERE folder_id=?1 AND stage='header')
         FROM folders WHERE id=?1",
        rusqlite::params![folder_id, remote.last().copied().unwrap_or(0)],
        |r| r.get(0),
    )?;
    if !complete {
        return Ok(Vec::new());
    }
    // Gmail may have already stored a label's object in another mailbox.
    // Ordinary IMAP keeps one local mapping for each distinct server copy.
    if !gmail {
        let stored: std::collections::HashSet<_> = local.iter().map(|(_, uid)| *uid).collect();
        if remote.iter().any(|uid| !stored.contains(&i64::from(*uid))) {
            return Ok(Vec::new());
        }
    }
    let mut threads = std::collections::BTreeSet::new();
    let mut copies = tx.prepare(
        "SELECT copy.uid FROM messages m JOIN messages copy ON copy.account_id=m.account_id
         AND copy.folder_id=m.folder_id AND copy.uid IS NOT NULL
         WHERE m.id=?1 AND (
           (m.gm_msgid IS NOT NULL AND m.gm_msgid=copy.gm_msgid)
           OR (m.gm_msgid IS NULL AND m.message_id=copy.message_id
               AND (m.size IS NULL OR copy.size IS NULL OR m.size=copy.size)
               AND (m.internal_date IS NULL OR copy.internal_date IS NULL OR m.internal_date=copy.internal_date)
               AND ((m.size IS NOT NULL AND copy.size IS NOT NULL AND m.internal_date IS NOT NULL
                     AND copy.internal_date IS NOT NULL) OR m.date=copy.date)
               AND m.subject=copy.subject AND m.from_addr IS copy.from_addr COLLATE NOCASE
               AND m.to_json=copy.to_json AND m.cc_json=copy.cc_json))",
    )?;
    for (id, thread, require_copy, reply_parent) in stale {
        if require_copy {
            let mut matched = false;
            for uid in copies.query_map([id], |r| r.get::<_, u32>(0))? {
                if remote.binary_search(&uid?).is_ok() {
                    matched = true;
                    break;
                }
            }
            if !matched {
                continue;
            }
        }
        if require_copy || reply_parent {
            // Old databases cannot establish provenance, and a reply's source
            // supplies its References at send time. Retain those rows and bytes.
            tx.execute(
                "UPDATE reset_message_rows SET retired=1 WHERE message_id=?1",
                [id],
            )?;
        } else {
            repo::messages::delete(tx, id)?;
        }
        threads.extend(thread);
    }
    for &thread in &threads {
        repo::threads::recompute(tx, thread)?;
    }
    Ok(threads.into_iter().collect())
}

/// Remove local messages whose UIDs vanished from the server (within the
/// synced window).
async fn reconcile_expunges(
    ctx: &SyncCtx,
    session: &mut Session,
    folder: &Folder,
    gmail: bool,
    expected_count: u32,
) -> Result<()> {
    let remote_uids = imap::uid_search_all(session).await?;
    if remote_uids.len() != expected_count as usize {
        // SEARCH and SELECT disagree. A concurrent arrival, expunge or an
        // incomplete listing can all produce this. Try again on the next pass.
        return Ok(());
    }
    let folder_id = folder.id;
    let cursor = folder.backfill_cursor.unwrap_or(i64::MAX);
    let newest = folder.last_seen_uid;

    let changed = write_folder_epoch(ctx, folder, move |tx| {
        let remote: std::collections::HashSet<i64> =
            remote_uids.iter().map(|u| *u as i64).collect();
        let local = repo::messages::uids_in_folder(tx, folder_id)?;
        repair_skipped_headers(tx, folder_id, &remote_uids, &local, cursor, newest)?;
        let mut changed_threads = retire_reset_rows(tx, folder_id, &remote_uids, &local, gmail)?;
        for (id, uid) in local {
            if uid >= cursor
                && !remote.contains(&uid)
                && let Some(row) = repo::messages::get_row(tx, id)?
            {
                // Skip if a pending action is mid-flight for it (a
                // local move produces exactly this state).
                if repo::actions::has_pending_for_message(tx, id)? {
                    continue;
                }
                repo::messages::delete(tx, id)?;
                if let Some(tid) = row.thread_id {
                    repo::threads::recompute(tx, tid)?;
                    if !changed_threads.contains(&tid) {
                        changed_threads.push(tid);
                    }
                }
            }
        }
        Ok(changed_threads)
    })
    .await?;

    if !changed.is_empty() {
        ctx.bus.emit(CoreEvent::MailUpdated {
            thread_ids: changed,
        });
    }
    Ok(())
}

/// One unit of backfill-pool work: a single folder's chunk of UIDs, pulled in
/// one batched FETCH.
struct BodyChunk {
    folder_id: i64,
    folder_name: String,
    uid_validity: Option<i64>,
    /// (message_id, uid) pairs.
    items: Vec<(i64, i64)>,
}

#[derive(Clone, Copy)]
struct FolderEpoch {
    id: i64,
    validity: Option<i64>,
}

impl From<&Folder> for FolderEpoch {
    fn from(folder: &Folder) -> Self {
        Self {
            id: folder.id,
            validity: folder.uidvalidity,
        }
    }
}

impl BodyChunk {
    fn epoch(&self) -> FolderEpoch {
        FolderEpoch {
            id: self.folder_id,
            validity: self.uid_validity,
        }
    }
}

#[derive(Clone)]
struct CurrentBodyRow {
    uid_validity: Option<i64>,
    folder_id: Option<i64>,
    uid: Option<i64>,
    body_state: String,
}

fn current_body_row(
    conn: &rusqlite::Connection,
    message_id: i64,
) -> Result<Option<CurrentBodyRow>> {
    Ok(conn
        .query_row(
            "SELECT m.folder_id, m.uid, m.body_state, f.uidvalidity FROM visible_messages m
             LEFT JOIN folders f ON f.id = m.folder_id WHERE m.id = ?1",
            rusqlite::params![message_id],
            |row| {
                Ok(CurrentBodyRow {
                    folder_id: row.get(0)?,
                    uid: row.get(1)?,
                    body_state: row.get(2)?,
                    uid_validity: row.get(3)?,
                })
            },
        )
        .optional()?)
}

fn matches_location(row: &CurrentBodyRow, epoch: FolderEpoch, uid: i64) -> bool {
    epoch.validity.is_some()
        && row.uid_validity == epoch.validity
        && row.folder_id == Some(epoch.id)
        && row.uid == Some(uid)
}

fn is_current_background_row(row: &CurrentBodyRow, epoch: FolderEpoch, uid: i64) -> bool {
    matches_location(row, epoch, uid) && row.body_state == "none"
}

enum BodyChunkError {
    /// The selected IMAP protocol stream is no longer safe to reuse. Reconnect
    /// and reduce the request before retrying.
    Reconnect(CoreError),
    /// A local DB/task/persistence error cannot be repaired by reconnecting to
    /// IMAP or bisecting the same request.
    Fatal(CoreError),
}

fn classify_body_chunk_error(error: CoreError) -> BodyChunkError {
    match error {
        error @ (CoreError::Imap(_) | CoreError::Network(_) | CoreError::Offline) => {
            BodyChunkError::Reconnect(error)
        }
        error => BodyChunkError::Fatal(error),
    }
}

#[derive(Clone)]
struct PlannedBodyFetch {
    message_id: i64,
    uid: u32,
    plan: crate::mime::MimePlan,
}

struct DecodedSelectiveContent {
    message_id: i64,
    uid: u32,
    plan: crate::mime::MimePlan,
    text_body: Option<String>,
    html_body: Option<String>,
    /// Parsed while decoding, so untrusted calendar data never runs on the
    /// DB writer thread.
    calendar_events: Vec<crate::calendar::IcsEvent>,
    snippet: String,
}

#[derive(Clone, Copy)]
enum SelectivePersistGuard {
    Background(FolderEpoch),
    Priority(FolderEpoch),
}

fn can_persist_selective_content(
    row: &CurrentBodyRow,
    guard: SelectivePersistGuard,
    uid: u32,
) -> bool {
    let (epoch, expected_state) = match guard {
        SelectivePersistGuard::Background(epoch) => (epoch, "none"),
        SelectivePersistGuard::Priority(epoch) => (epoch, "fetching"),
    };
    matches_location(row, epoch, i64::from(uid)) && row.body_state == expected_state
}

fn planned_text_bytes(item: &PlannedBodyFetch) -> u64 {
    item.plan
        .text_sections
        .iter()
        .map(|section| u64::from(section.size))
        .sum::<u64>()
        .max(1)
}

/// Split one shared-layout group by both UID count and BODYSTRUCTURE's encoded
/// byte estimate. The first oversized message still gets its own batch.
fn selective_fetch_batches(
    items: Vec<PlannedBodyFetch>,
    max_bytes: u64,
) -> Vec<Vec<PlannedBodyFetch>> {
    let mut batches = Vec::new();
    let mut batch = Vec::new();
    let mut bytes = 0u64;
    for item in items {
        let item_bytes = planned_text_bytes(&item);
        if !batch.is_empty()
            && (batch.len() >= BODY_FETCH_CHUNK || bytes.saturating_add(item_bytes) > max_bytes)
        {
            batches.push(std::mem::take(&mut batch));
            bytes = 0;
        }
        bytes = bytes.saturating_add(item_bytes);
        batch.push(item);
    }
    if !batch.is_empty() {
        batches.push(batch);
    }
    batches
}

#[cfg(test)]
mod content_batch_tests {
    use super::*;

    async fn context() -> (tempfile::TempDir, SyncCtx) {
        let root = tempfile::tempdir().unwrap();
        let paths = Paths::for_tests(root.path());
        let db = Db::open(&paths.db_file()).unwrap();
        db.write(|conn| {
            crate::db::testutil::seed_account(conn);
            conn.execute("UPDATE folders SET uidvalidity = 10 WHERE id = 1", [])?;
            Ok(())
        })
        .await
        .unwrap();
        (
            root,
            SyncCtx {
                db,
                bus: EventBus::new(),
                paths: Arc::new(paths),
                tokens: TokenProvider::new(),
                send_fence: None,
                last_checked: None,
            },
        )
    }

    fn attachment_only_item(message_id: i64, uid: u32) -> PlannedBodyFetch {
        PlannedBodyFetch {
            message_id,
            uid,
            plan: crate::mime::MimePlan {
                version: crate::mime::MIME_PLAN_VERSION,
                text_sections: Vec::new(),
                attachments: vec![crate::mime::PlannedAttachment {
                    section: "1".into(),
                    filename: Some("synthetic.png".into()),
                    mime_type: "image/png".into(),
                    size: 100,
                    content_id: None,
                    is_inline: false,
                    transfer_encoding: "base64".into(),
                }],
            },
        }
    }

    #[tokio::test]
    async fn attachment_only_body_completes_without_downloading_attachment_bytes() {
        let (_root, ctx) = context().await;
        let id = ctx
            .db
            .write(|conn| {
                Ok(crate::db::testutil::seed_message(
                    conn,
                    "synthetic@test.dev",
                    "synthetic",
                    false,
                )
                .1)
            })
            .await
            .unwrap();
        let row = ctx
            .db
            .read(move |conn| Ok(repo::messages::get_row(conn, id)?.unwrap()))
            .await
            .unwrap();
        let content =
            attachment_only_content(attachment_only_item(id, row.uid.unwrap() as u32)).unwrap();
        assert!(content.text_body.is_none());
        assert_eq!(
            persist_selective_batch(
                &ctx,
                1,
                SelectivePersistGuard::Background(FolderEpoch {
                    id: 1,
                    validity: Some(10)
                }),
                vec![content]
            )
            .await
            .unwrap(),
            1
        );
        ctx.db.read(move |conn| {
            assert_eq!(repo::messages::get_row(conn, id)?.unwrap().body_state, "cached");
            let cached_attachment_bytes: i64 = conn.query_row(
                "SELECT COUNT(*) FROM attachments WHERE message_id = ?1 AND file_path IS NOT NULL", [id], |row| row.get(0),
            )?;
            assert_eq!(cached_attachment_bytes, 0);
            assert!(background_body_candidates(conn, FolderEpoch { id: 1, validity: Some(10) })?.is_empty());
            Ok(())
        }).await.unwrap();
        let mut unknown = attachment_only_item(id, 1);
        unknown.plan.attachments.clear();
        assert!(attachment_only_content(unknown).is_err());
        // Explicit-open decoding still uses the existing raw-MIME fallback.
        assert!(decode_selective_content(attachment_only_item(id, 1), Vec::new()).is_err());
    }

    #[test]
    fn an_omitted_empty_part_is_not_a_failure() {
        let section =
            |section: &str, kind, mime_type: &str, size| crate::mime::PlannedTextSection {
                section: section.into(),
                kind,
                mime_type: mime_type.into(),
                charset: Some("utf-8".into()),
                transfer_encoding: "7bit".into(),
                size,
            };
        // Outlook's meeting invites: an empty HTML part, then the readable one.
        let item = |html_size| PlannedBodyFetch {
            message_id: 7,
            uid: 70,
            plan: crate::mime::MimePlan {
                version: crate::mime::MIME_PLAN_VERSION,
                text_sections: vec![
                    section(
                        "1",
                        crate::mime::TextSectionKind::Html,
                        "text/html",
                        html_size,
                    ),
                    section("2", crate::mime::TextSectionKind::Plain, "text/plain", 5),
                ],
                attachments: Vec::new(),
            },
        };
        let served = || {
            vec![imap::FetchedSection {
                section: "2".into(),
                mime_header: b"Content-Type: text/plain; charset=utf-8\r\n\r\n".to_vec(),
                body: b"Hello".to_vec(),
            }]
        };

        let content = decode_selective_content(item(0), served()).unwrap();
        assert_eq!(content.text_body.as_deref(), Some("Hello"));
        assert!(content.html_body.is_none());

        // A part with content the server leaves out is still a failure.
        let Err(error) = decode_selective_content(item(120), served()) else {
            panic!("a missing non-empty part must fail");
        };
        assert!(error.to_string().contains("omitted planned MIME section 1"));
    }

    #[tokio::test]
    async fn malformed_content_keeps_durable_capped_retry_without_no_progress_error() {
        let (_root, ctx) = context().await;
        let id = ctx
            .db
            .write(|conn| {
                Ok(crate::db::testutil::seed_message(
                    conn,
                    "synthetic@test.dev",
                    "synthetic",
                    false,
                )
                .1)
            })
            .await
            .unwrap();
        let first_attempt_at = now_ms();
        record_content_failure_details(
            &ctx,
            vec![(id, "invalid Base64 selective MIME section".into())],
        )
        .await
        .unwrap();
        ctx.db.read(move |conn| {
            let (attempts, retry_at): (i64, i64) = conn.query_row(
                "SELECT attempts, next_retry_at FROM sync_failures WHERE stage = 'content' AND message_id = ?1", [id], |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            assert_eq!(attempts, 1);
            assert!(retry_at >= first_attempt_at + 60_000);
            assert!(background_body_candidates(conn, FolderEpoch { id: 1, validity: Some(10) })?.is_empty());
            assert_eq!(repo::messages::get_row(conn, id)?.unwrap().body_state, "none");
            Ok(())
        }).await.unwrap();
        ctx.db.write(move |conn| {
            conn.execute("UPDATE sync_failures SET attempts = 472, next_retry_at = 0 WHERE message_id = ?1", [id])?;
            Ok(())
        }).await.unwrap();
        let repeated_at = now_ms();
        record_content_failure_details(
            &ctx,
            vec![(id, "invalid Base64 selective MIME section".into())],
        )
        .await
        .unwrap();
        ctx.db.read(move |conn| {
            let (attempts, retry_at): (i64, i64) = conn.query_row(
                "SELECT attempts, next_retry_at FROM sync_failures WHERE stage = 'content' AND message_id = ?1", [id], |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            assert_eq!(attempts, 473);
            assert!(retry_at >= repeated_at + 3_600_000);
            assert!(retry_at <= now_ms() + 3_600_000);
            Ok(())
        }).await.unwrap();
        let config = ctx
            .db
            .read(|conn| Ok(repo::accounts::get_config(conn, 1)?.unwrap()))
            .await
            .unwrap();
        // All work is durably deferred: drain completes without connecting or
        // fabricating a generic no-progress protocol failure.
        drain_missing_bodies(&ctx, &config).await.unwrap();
        assert_eq!(content_retry_delay_ms(0), 60_000);
        assert_eq!(content_retry_delay_ms(1), 120_000);
        assert_eq!(content_retry_delay_ms(i64::MAX), 3_600_000);
    }

    #[tokio::test]
    async fn moved_and_tombstoned_rows_are_not_fetched_cached_or_failed() {
        let (_root, ctx) = context().await;
        let (moved, deleted) = ctx
            .db
            .write(|conn| {
                let moved =
                    crate::db::testutil::seed_message(conn, "synthetic@test.dev", "moved", false).1;
                let (thread_id, deleted) =
                    crate::db::testutil::seed_message(conn, "synthetic@test.dev", "deleted", false);
                let uid = repo::messages::get_row(conn, deleted)?
                    .unwrap()
                    .uid
                    .unwrap();
                conn.execute("UPDATE messages SET uid = NULL WHERE id = ?1", [moved])?;
                repo::actions::enqueue(
                    conn,
                    1,
                    crate::trash::KIND,
                    Some(deleted),
                    Some(thread_id),
                    &serde_json::json!({"accountId":1,"folderId":1,"uid":uid,"uidValidity":10}),
                    None,
                )?;
                Ok((moved, deleted))
            })
            .await
            .unwrap();
        ctx.db
            .read(move |conn| {
                assert!(
                    background_body_candidates(
                        conn,
                        FolderEpoch {
                            id: 1,
                            validity: Some(10)
                        }
                    )?
                    .is_empty()
                );
                assert!(current_body_row(conn, deleted)?.is_none());
                Ok(())
            })
            .await
            .unwrap();
        let chunk = BodyChunk {
            folder_id: 1,
            folder_name: "INBOX".into(),
            uid_validity: Some(10),
            items: vec![(moved, 1), (deleted, 2)],
        };
        record_background_content_failures(
            &ctx,
            &chunk,
            vec![
                (moved, "stale missing UID".into()),
                (deleted, "deleted while fetching".into()),
            ],
        )
        .await
        .unwrap();
        let contents = vec![
            attachment_only_content(attachment_only_item(moved, 1)).unwrap(),
            attachment_only_content(attachment_only_item(deleted, 2)).unwrap(),
        ];
        assert_eq!(
            persist_selective_batch(
                &ctx,
                1,
                SelectivePersistGuard::Background(FolderEpoch {
                    id: 1,
                    validity: Some(10)
                }),
                contents
            )
            .await
            .unwrap(),
            0
        );
        ctx.db
            .read(|conn| {
                let failures: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM sync_failures WHERE stage = 'content'",
                    [],
                    |row| row.get(0),
                )?;
                assert_eq!(failures, 0);
                Ok(())
            })
            .await
            .unwrap();
    }

    fn item(id: i64, size: u32) -> PlannedBodyFetch {
        PlannedBodyFetch {
            message_id: id,
            uid: id as u32,
            plan: crate::mime::MimePlan {
                version: crate::mime::MIME_PLAN_VERSION,
                text_sections: vec![crate::mime::PlannedTextSection {
                    section: "1".into(),
                    kind: crate::mime::TextSectionKind::Plain,
                    mime_type: "text/plain".into(),
                    charset: Some("utf-8".into()),
                    transfer_encoding: "8bit".into(),
                    size,
                }],
                attachments: Vec::new(),
            },
        }
    }

    #[test]
    fn settled_zero_cache_chunk_visits_stale_and_deferred_rows_once() {
        let visited = std::sync::Mutex::new(std::collections::HashSet::new());
        let chunk = BodyChunk {
            folder_id: 1,
            folder_name: "INBOX".into(),
            uid_validity: Some(10),
            items: vec![(1, 41), (2, 42), (3, 43)],
        };
        // No cached bodies are required to settle a chunk: a vanished UID,
        // deferred decode error, and priority-owned row all leave this drain.
        mark_body_chunk_visited(&visited, &chunk);
        let next_scan = [(1, 41), (2, 42), (3, 43), (4, 44)];
        let next: Vec<_> = next_scan
            .into_iter()
            .filter(|(id, _)| !visited.lock().unwrap().contains(id))
            .collect();
        assert_eq!(next, [(4, 44)]);
        mark_body_chunk_visited(&visited, &chunk);
        assert_eq!(visited.lock().unwrap().len(), 3);
    }

    #[test]
    fn batch_packing_uses_two_fetches_for_three_hundred_small_messages() {
        let items = (1..=300).map(|id| item(id, 1_000)).collect();
        let batches = selective_fetch_batches(items, MAX_SELECTIVE_BATCH_BYTES);
        assert_eq!(batches.iter().map(Vec::len).collect::<Vec<_>>(), [200, 100]);
    }

    #[test]
    fn batch_packing_honors_bytes_and_keeps_oversized_singletons() {
        let batches = selective_fetch_batches(vec![item(1, 40), item(2, 40), item(3, 40)], 100);
        assert_eq!(batches.iter().map(Vec::len).collect::<Vec<_>>(), [2, 1]);

        let batches = selective_fetch_batches(vec![item(1, 120), item(2, 10)], 100);
        assert_eq!(batches.iter().map(Vec::len).collect::<Vec<_>>(), [1, 1]);
    }

    #[tokio::test]
    async fn delayed_reads_cannot_publish_into_reused_uid_after_a_mailbox_reset() {
        let (_root, ctx) = context().await;
        let (id, uid, config) = ctx
            .db
            .write(|conn| {
                let (_, id) =
                    crate::db::testutil::seed_message(conn, "old@example.test", "reset", false);
                let uid = repo::messages::get_row(conn, id)?.unwrap().uid.unwrap() as u32;
                let tx = conn.transaction()?;
                repo::folders::reset_uid_mappings(&tx, 1)?;
                repo::folders::set_uid_state(&tx, 1, Some(11), Some(i64::from(uid) + 1), None)?;
                // Both database row and numeric UID survive the reset and are rebound.
                tx.execute("UPDATE messages SET uid=?2 WHERE id=?1", (id, uid))?;
                tx.commit()?;
                Ok((id, uid, repo::accounts::get_config(conn, 1)?.unwrap()))
            })
            .await
            .unwrap();

        let old = FolderEpoch {
            id: 1,
            validity: Some(10),
        };
        let current = FolderEpoch {
            id: 1,
            validity: Some(11),
        };
        let stale = SelectivePersistGuard::Background(old);
        let content = attachment_only_content(attachment_only_item(id, uid)).unwrap();
        assert_eq!(
            persist_selective_batch(&ctx, 1, stale, vec![content])
                .await
                .unwrap(),
            0
        );
        let first = b"From: old@example.test\r\nSubject: old\r\n\r\nPrevious mailbox";
        persist_body(&ctx, &config, id, uid, first, stale)
            .await
            .unwrap();
        record_content_failure(
            &ctx,
            stale,
            id,
            i64::from(uid),
            &CoreError::Mime("old response".into()),
        )
        .await;
        ctx.db
            .write(move |c| {
                let row = repo::messages::get_row(c, id)?.unwrap();
                assert_eq!(row.body_state, "none");
                assert!(row.raw_path.is_none());
                assert!(repo::messages::mime_plan(c, id)?.is_none());
                for table in ["attachments", "message_bodies", "sync_failures"] {
                    let count: i64 = c.query_row(
                        &format!("SELECT COUNT(*) FROM {table} WHERE message_id=?1"),
                        [id],
                        |r| r.get(0),
                    )?;
                    assert_eq!(count, 0, "{table}");
                }
                let (folder, claimed_uid, _) = claim_body_request(c, id)?.unwrap();
                assert_eq!((folder.uidvalidity, claimed_uid), (Some(11), uid));
                Ok(())
            })
            .await
            .unwrap();
        let dir = ctx.paths.mail_dir(1);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);

        let fresh = b"From: current@example.test\r\nSubject: new\r\n\r\nCurrent mailbox";
        release_body_requests(
            &ctx,
            vec![(
                id,
                CurrentBodyRow {
                    folder_id: Some(1),
                    uid_validity: old.validity,
                    uid: Some(i64::from(uid)),
                    body_state: "fetching".into(),
                },
            )],
        )
        .await;
        let old_priority = SelectivePersistGuard::Priority(old);
        persist_body(&ctx, &config, id, uid, first, old_priority)
            .await
            .unwrap();
        persist_body(
            &ctx,
            &config,
            id,
            uid,
            fresh,
            SelectivePersistGuard::Priority(current),
        )
        .await
        .unwrap();
        // A late second response must not overwrite or unlink the accepted file.
        persist_body(&ctx, &config, id, uid, first, old_priority)
            .await
            .unwrap();
        let path = ctx
            .db
            .read(move |c| {
                let body: String = c.query_row(
                    "SELECT text_body FROM message_bodies WHERE message_id=?1",
                    [id],
                    |r| r.get(0),
                )?;
                assert_eq!(body.trim(), "Current mailbox");
                Ok(repo::messages::get_row(c, id)?.unwrap().raw_path.unwrap())
            })
            .await
            .unwrap();
        assert_eq!(std::fs::read(path).unwrap(), fresh);
        assert_eq!(std::fs::read_dir(dir).unwrap().count(), 1);
    }

    #[test]
    fn background_row_guard_rejects_stale_location_and_state() {
        let current = CurrentBodyRow {
            uid_validity: Some(10),
            folder_id: Some(7),
            uid: Some(42),
            body_state: "none".into(),
        };
        let epoch = FolderEpoch {
            id: 7,
            validity: Some(10),
        };
        assert!(is_current_background_row(&current, epoch, 42));

        for stale in [
            CurrentBodyRow {
                folder_id: Some(8),
                ..current.clone()
            },
            CurrentBodyRow {
                uid: Some(43),
                ..current.clone()
            },
            CurrentBodyRow {
                body_state: "fetching".into(),
                ..current.clone()
            },
            CurrentBodyRow {
                body_state: "cached".into(),
                ..current.clone()
            },
        ] {
            assert!(!is_current_background_row(&stale, epoch, 42));
        }
    }

    #[test]
    fn only_protocol_transport_errors_request_reconnect() {
        assert!(matches!(
            classify_body_chunk_error(CoreError::Imap("protocol".into())),
            BodyChunkError::Reconnect(_)
        ));
        assert!(matches!(
            classify_body_chunk_error(CoreError::Network("transport".into())),
            BodyChunkError::Reconnect(_)
        ));
        assert!(matches!(
            classify_body_chunk_error(CoreError::Offline),
            BodyChunkError::Reconnect(_)
        ));
        assert!(matches!(
            classify_body_chunk_error(CoreError::Other("join failure".into())),
            BodyChunkError::Fatal(_)
        ));
        assert!(matches!(
            classify_body_chunk_error(CoreError::Mime("decode failure".into())),
            BodyChunkError::Fatal(_)
        ));
    }

    /// A Gmail Sent message (UID 25) and its twin under the same Message-ID
    /// (UID 26), from a database first synced by 0.2.45: UID 25 is
    /// multipart/mixed(alternative(plain, html), pdf) but held UID 26's flat
    /// plan, so it fetched the alternative container and the twin's PDF
    /// section as text. Returns (stored, server).
    fn twin_plans() -> (crate::mime::MimePlan, crate::mime::MimePlan) {
        use crate::mime::{MimePlan, PlannedAttachment, PlannedTextSection, TextSectionKind};
        let text = |section: &str, kind, mime_type: &str, size| PlannedTextSection {
            section: section.into(),
            kind,
            mime_type: mime_type.into(),
            charset: Some("utf-8".into()),
            transfer_encoding: "base64".into(),
            size,
        };
        let pdf = |section: &str| PlannedAttachment {
            section: section.into(),
            filename: Some("scan.pdf".into()),
            mime_type: "application/pdf".into(),
            size: 1_136_956,
            content_id: None,
            is_inline: false,
            transfer_encoding: "base64".into(),
        };
        let stored = MimePlan {
            version: crate::mime::MIME_PLAN_VERSION,
            text_sections: vec![
                text("1", TextSectionKind::Html, "text/html", 326),
                text("2", TextSectionKind::Plain, "text/plain", 38),
            ],
            attachments: vec![pdf("3")],
        };
        let server = MimePlan {
            version: crate::mime::MIME_PLAN_VERSION,
            text_sections: vec![
                text("1.1", TextSectionKind::Plain, "text/plain", 38),
                text("1.2", TextSectionKind::Html, "text/html", 326),
            ],
            attachments: vec![pdf("2")],
        };
        (stored, server)
    }

    #[test]
    fn only_failed_messages_whose_server_plan_differs_are_stale() {
        let (stored, server) = twin_plans();
        let failures = vec![
            (7, "invalid Base64 selective MIME section".to_string()),
            (8, "server omitted selective content for UID 26".to_string()),
            (9, "server omitted selective content for UID 27".to_string()),
        ];
        let known = std::collections::HashMap::from([
            (7, (25, stored.clone())),
            (8, (26, server.clone())),
            (9, (27, stored.clone())),
        ]);
        let discovered =
            std::collections::HashMap::from([(25, server.clone()), (26, server.clone())]);
        // 7: the plan changed. 8: same plan, a real failure. 9: no structure.
        assert_eq!(
            stale_plans(&failures, &known, &discovered),
            vec![(7, 25, server)]
        );
    }

    #[tokio::test]
    async fn refreshed_plan_replaces_a_twin_plan_and_makes_the_message_due() {
        let (_root, ctx) = context().await;
        let (stored, server) = twin_plans();
        let epoch = FolderEpoch {
            id: 1,
            validity: Some(10),
        };
        let seed = (stored.clone(), server.clone());
        let (id, uid) = ctx
            .db
            .write(move |conn| {
                let (stored, server) = seed;
                let (_, id) = crate::db::testutil::seed_message(conn, "me@test.dev", "Scan", false);
                let uid: i64 =
                    conn.query_row("SELECT uid FROM messages WHERE id = ?1", [id], |r| r.get(0))?;
                repo::messages::set_mime_plan(conn, id, Some(&stored))?;
                // Its own PDF (section 2) plus the twin's (section 3).
                repo::messages::upsert_planned_attachments(
                    conn,
                    id,
                    &[server.attachments[0].clone(), stored.attachments[0].clone()],
                )?;
                repo::sync_failures::record_content(
                    conn,
                    id,
                    Some(i64::MAX),
                    "invalid Base64 selective MIME section",
                )?;
                Ok((id, uid as u32))
            })
            .await
            .unwrap();

        // A row that moved to another UID meanwhile is left alone.
        assert!(
            persist_refreshed_plans(&ctx, epoch, vec![(id, uid + 1, server.clone())])
                .await
                .unwrap()
                .is_empty()
        );
        let refreshed = persist_refreshed_plans(&ctx, epoch, vec![(id, uid, server.clone())])
            .await
            .unwrap();
        assert_eq!(refreshed, std::collections::HashSet::from([id]));

        ctx.db
            .read(move |conn| {
                assert_eq!(repo::messages::mime_plan(conn, id)?, Some(server));
                let sections: Vec<String> = conn
                    .prepare("SELECT imap_section FROM attachments WHERE message_id = ?1")?
                    .query_map([id], |row| row.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                assert_eq!(sections, ["2"]);
                let failures: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM sync_failures WHERE stage = 'content' AND message_id = ?1",
                    [id],
                    |row| row.get(0),
                )?;
                assert_eq!(failures, 0);
                assert!(
                    background_body_candidates(conn, epoch)?
                        .iter()
                        .any(|(message_id, _)| *message_id == id)
                );
                Ok(())
            })
            .await
            .unwrap();
    }
}

/// Background body backfill. Waits for a nudge from the sync actor (headers
/// just landed) or a periodic backstop tick, then drains every missing body
/// for the account with up to BODY_POOL_CONNS concurrent IMAP connections.
/// Runs beside the main actor, so folder/header sync, IDLE, and offline
/// actions never wait behind bulk body downloads. Exits when the account
/// handle is dropped (the nudge channel closes).
async fn run_backfill_pool(
    ctx: SyncCtx,
    config: AccountConfig,
    mut rx: mpsc::UnboundedReceiver<()>,
) {
    let account_id = config.id;
    loop {
        if let Ok(None) =
            tokio::time::timeout(std::time::Duration::from_secs(CYCLE_SECS), rx.recv()).await
        {
            return; // channel closed: account removed / shutdown
        }
        // Coalesce nudges that piled up while the previous drain ran.
        while rx.try_recv().is_ok() {}
        if let Err(e) = drain_missing_bodies(&ctx, &config).await {
            tracing::warn!(account_id, error = %e, "body backfill: drain failed");
        }
    }
}

fn background_body_candidates(
    conn: &rusqlite::Connection,
    epoch: FolderEpoch,
) -> Result<Vec<(i64, i64)>> {
    let mut candidates = Vec::new();
    for (message_id, uid) in repo::messages::missing_bodies(conn, epoch.id, i64::MAX)? {
        if current_body_row(conn, message_id)?
            .is_some_and(|row| is_current_background_row(&row, epoch, uid))
        {
            candidates.push((message_id, uid));
        }
    }
    Ok(candidates)
}

/// Fetch ALL missing bodies for the account, inbox first, by handing
/// folder-grouped chunks to a shared queue serviced by up to BODY_POOL_CONNS
/// parallel connections. Every settled chunk is visited once per drain, even
/// when concurrent moves/readers make it stale. Real transport failures abort;
/// content failures keep durable retry deadlines instead of spinning.
async fn drain_missing_bodies(ctx: &SyncCtx, config: &AccountConfig) -> Result<()> {
    use std::collections::{HashSet, VecDeque};
    use std::sync::atomic::{AtomicU64, Ordering};

    let account_id = config.id;
    // Every settled chunk is visited once: successful, deferred, and stale rows
    // all count as handled work even when no bodies were cached.
    let skip: Arc<std::sync::Mutex<HashSet<i64>>> = Arc::default();
    let mut did_work = false;

    loop {
        let folders = ctx
            .db
            .read(move |conn| repo::folders::list(conn, Some(account_id)))
            .await?;
        let mut ordered: Vec<&Folder> = folders.iter().collect();
        ordered.sort_by_key(|f| match f.role.as_deref() {
            Some(roles::INBOX) => 0,
            Some(roles::SENT) => 1,
            _ => 2,
        });

        let mut chunks: VecDeque<BodyChunk> = VecDeque::new();
        for folder in ordered {
            if folder.role.as_deref() == Some(roles::ALL) && config.provider != Provider::Gmail {
                continue;
            }
            let epoch = folder.into();
            let missing = ctx
                .db
                .read(move |conn| background_body_candidates(conn, epoch))
                .await?;
            let missing: Vec<(i64, i64)> = {
                let skip = skip.lock().unwrap();
                missing
                    .into_iter()
                    .filter(|(mid, _)| !skip.contains(mid))
                    .collect()
            };
            for chunk in missing.chunks(BODY_FETCH_CHUNK) {
                chunks.push_back(BodyChunk {
                    folder_id: folder.id,
                    folder_name: folder.imap_name.clone(),
                    uid_validity: folder.uidvalidity,
                    items: chunk.to_vec(),
                });
            }
        }

        if chunks.is_empty() {
            if did_work {
                tracing::info!(account_id, "body backfill: drained");
            }
            return Ok(());
        }
        did_work = true;
        tracing::debug!(
            account_id,
            chunks = chunks.len(),
            "body backfill: starting round"
        );

        // Fan the queue out to a pool of connections. Each worker owns its own
        // session and pops chunks until the queue is empty or its connection
        // breaks, so a slow chunk never stalls the others. Office 365 throttles
        // concurrent IMAP FETCH streams hard (it resets extra connections), so
        // it gets a smaller pool - more workers there just die and burn
        // reconnect round-trips.
        let cap = match config.provider {
            Provider::Microsoft => 1,
            _ => BODY_POOL_CONNS,
        };
        let workers = cap.min(chunks.len());
        let queue = Arc::new(tokio::sync::Mutex::new(chunks));
        let persisted = Arc::new(AtomicU64::new(0));
        // Dropped with this function, the set takes its workers along.
        let mut handles = tokio::task::JoinSet::new();
        for _ in 0..workers {
            handles.spawn(body_worker(
                ctx.clone(),
                config.clone(),
                queue.clone(),
                skip.clone(),
                persisted.clone(),
            ));
        }
        let mut worker_error = None;
        while let Some(result) = handles.join_next().await {
            match result {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    if worker_error.is_none() {
                        worker_error = Some(error);
                    }
                }
                Err(error) => {
                    if worker_error.is_none() {
                        worker_error = Some(CoreError::Other(format!(
                            "body worker task failed: {error}"
                        )));
                    }
                }
            }
        }
        if let Some(error) = worker_error {
            return Err(error);
        }
        tracing::debug!(
            account_id,
            cached = persisted.load(Ordering::Relaxed),
            visited = skip.lock().unwrap().len(),
            "body backfill: round settled; rescanning eligible work"
        );
        // Deferred content failures retain their durable retry deadlines. Stale
        // locations and priority-owned rows are visited too, not false network
        // failures. Re-scan picks up new headers without retrying this round.
    }
}

fn mark_body_chunk_visited(
    visited: &std::sync::Mutex<std::collections::HashSet<i64>>,
    chunk: &BodyChunk,
) {
    visited
        .lock()
        .unwrap()
        .extend(chunk.items.iter().map(|(id, _)| *id));
}

/// One backfill-pool connection: pops chunks off the shared queue until it is
/// empty or the connection breaks. On error the chunk goes back on the queue
/// for the surviving workers (or the next round).
async fn body_worker(
    ctx: SyncCtx,
    config: AccountConfig,
    queue: Arc<tokio::sync::Mutex<std::collections::VecDeque<BodyChunk>>>,
    skip: Arc<std::sync::Mutex<std::collections::HashSet<i64>>>,
    persisted: Arc<std::sync::atomic::AtomicU64>,
) -> Result<()> {
    let account_id = config.id;
    let mut session = match connect(&ctx, &config).await {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(account_id, error = %e, "body worker: connect failed");
            return Err(e);
        }
    };
    let mut selected: Option<(String, Option<i64>)> = None;
    loop {
        let chunk = queue.lock().await.pop_front();
        let Some(chunk) = chunk else { break };
        let chunk_started = std::time::Instant::now();
        match fetch_body_chunk(&ctx, &config, &mut session, &mut selected, &chunk, &skip).await {
            Ok(n) => {
                mark_body_chunk_visited(&skip, &chunk);
                persisted.fetch_add(n, std::sync::atomic::Ordering::Relaxed);
                if n > 0 {
                    let elapsed = chunk_started.elapsed();
                    let rate = n as f64 / elapsed.as_secs_f64().max(0.001);
                    tracing::info!(
                        account_id,
                        cached = n,
                        elapsed_ms = elapsed.as_millis() as u64,
                        messages_per_second = rate,
                        "body backfill: selective batch cached"
                    );
                }
                // Live "Sync x/total": one COUNT per chunk, not per message.
                let (done, total) = ctx
                    .db
                    .read(move |conn| repo::messages::body_progress(conn, account_id))
                    .await
                    .unwrap_or((0, 0));
                ctx.bus.emit(CoreEvent::SyncProgress(SyncProgress {
                    account_id,
                    folder: chunk.folder_name.clone(),
                    phase: "bodies".into(),
                    done,
                    total,
                }));
                emit_sync_status(&ctx, account_id).await;
            }
            Err(BodyChunkError::Reconnect(error)) => {
                tracing::warn!(account_id, error = %error, "body worker: IMAP chunk failed");
                let mut retry = chunk;
                // A response the parser rejects fails the same way every time
                // (#101). Set the message it names aside - or the last one left
                // after bisecting - and go on with the rest on a new session.
                if let Some(rejected) = imap::unparseable_response(&error) {
                    let position = rejected
                        .and_then(|uid| {
                            retry
                                .items
                                .iter()
                                .position(|(_, item_uid)| *item_uid == i64::from(uid))
                        })
                        .or((retry.items.len() == 1).then_some(0));
                    if let Some(position) = position {
                        let (message_id, uid) = retry.items.remove(position);
                        skip.lock().unwrap().insert(message_id);
                        drop(session);
                        session = match connect(&ctx, &config).await {
                            Ok(fresh) => fresh,
                            Err(connect_error) => {
                                tracing::warn!(
                                    account_id,
                                    error = %connect_error,
                                    "body worker: reconnect after unparseable response failed"
                                );
                                record_content_failure(
                                    &ctx,
                                    SelectivePersistGuard::Background(retry.epoch()),
                                    message_id,
                                    uid,
                                    &error,
                                )
                                .await;
                                if !retry.items.is_empty() {
                                    queue.lock().await.push_front(retry);
                                }
                                return Err(error);
                            }
                        };
                        selected = None;
                        if !read_unparseable_body(
                            &ctx,
                            &config,
                            &mut session,
                            &retry,
                            message_id,
                            uid,
                        )
                        .await
                        {
                            match connect(&ctx, &config).await {
                                Ok(fresh) => session = fresh,
                                Err(connect_error) => {
                                    if !retry.items.is_empty() {
                                        queue.lock().await.push_front(retry);
                                    }
                                    return Err(connect_error);
                                }
                            }
                        }
                        if !retry.items.is_empty() {
                            queue.lock().await.push_front(retry);
                        }
                        continue;
                    }
                }
                if retry.items.len() > 1 {
                    // A timeout or server-side response-size limit must not let
                    // one large batch block every sibling forever. Bisect,
                    // reconnect (the timed-out protocol stream is not safely
                    // reusable), and retry the two halves on a fresh session.
                    let right_items = retry.items.split_off(retry.items.len() / 2);
                    let right = BodyChunk {
                        folder_id: retry.folder_id,
                        folder_name: retry.folder_name.clone(),
                        uid_validity: retry.uid_validity,
                        items: right_items,
                    };
                    {
                        let mut pending = queue.lock().await;
                        pending.push_front(right);
                        pending.push_front(retry);
                    }
                    drop(session);
                    match connect(&ctx, &config).await {
                        Ok(fresh) => {
                            session = fresh;
                            selected = None;
                            continue;
                        }
                        Err(connect_error) => tracing::warn!(
                            account_id,
                            error = %connect_error,
                            "body worker: reconnect after batch split failed"
                        ),
                    }
                } else {
                    queue.lock().await.push_front(retry);
                }
                // A singleton failure waits for the next periodic retry rather
                // than spinning. Dropping the session closes it.
                return Err(error);
            }
            Err(BodyChunkError::Fatal(error)) => {
                tracing::warn!(
                    account_id,
                    error = %error,
                    "body worker: local batch failure; aborting drain without reconnect"
                );
                return Err(error);
            }
        }
    }
    imap::logout(session).await;
    Ok(())
}

/// Fetch one chunk's bodies over `session` and persist them. Returns how many
/// bodies were cached. UIDs the server didn't return have vanished; they go
/// into `skip` so the drain terminates (expunge reconciliation drops the rows).
async fn fetch_body_chunk(
    ctx: &SyncCtx,
    config: &AccountConfig,
    session: &mut Session,
    selected: &mut Option<(String, Option<i64>)>,
    chunk: &BodyChunk,
    skip: &std::sync::Mutex<std::collections::HashSet<i64>>,
) -> std::result::Result<u64, BodyChunkError> {
    // The main actor can rename/reset a folder while this background queue is
    // waiting. Do not use a stale folder snapshot, especially across a
    // UIDVALIDITY reset where the same numeric UID can name different mail.
    let folder_is_current = ctx
        .db
        .read({
            let folder_id = chunk.folder_id;
            let folder_name = chunk.folder_name.clone();
            let uid_validity = chunk.uid_validity;
            move |conn| {
                Ok(repo::folders::get(conn, folder_id)?.is_some_and(|folder| {
                    folder.imap_name == folder_name && folder.uidvalidity == uid_validity
                }))
            }
        })
        .await
        .map_err(BodyChunkError::Fatal)?;
    if !folder_is_current {
        skip.lock()
            .unwrap()
            .extend(chunk.items.iter().map(|(message_id, _)| *message_id));
        return Ok(0);
    }

    let selected_matches = selected.as_ref().is_some_and(|(name, uid_validity)| {
        name == &chunk.folder_name && *uid_validity == chunk.uid_validity
    });
    if !selected_matches {
        let mailbox = imap::select(session, &chunk.folder_name)
            .await
            .map_err(BodyChunkError::Reconnect)?;
        if mailbox.uid_validity != chunk.uid_validity {
            tracing::warn!(
                folder_id = chunk.folder_id,
                folder = %chunk.folder_name,
                queued_uidvalidity = ?chunk.uid_validity,
                selected_uidvalidity = ?mailbox.uid_validity,
                "body backfill: stale folder UIDVALIDITY; skipping queued rows"
            );
            skip.lock()
                .unwrap()
                .extend(chunk.items.iter().map(|(message_id, _)| *message_id));
            return Ok(0);
        }
        *selected = Some((chunk.folder_name.clone(), mailbox.uid_validity));
    }

    let (planned, mut failures) = prepare_body_fetches(ctx, session, chunk.epoch(), &chunk.items)
        .await
        .map_err(classify_body_chunk_error)?;
    let mut groups: std::collections::BTreeMap<Vec<String>, Vec<PlannedBodyFetch>> =
        std::collections::BTreeMap::new();
    let mut metadata_only = Vec::new();
    for item in planned {
        if item.plan.text_sections.is_empty() {
            let message_id = item.message_id;
            match attachment_only_content(item) {
                Ok(content) => metadata_only.push(content),
                Err(error) => failures.push((message_id, error.to_string())),
            }
            continue;
        }
        groups
            .entry(item.plan.text_section_ids())
            .or_default()
            .push(item);
    }

    for (message_id, _) in &failures {
        skip.lock().unwrap().insert(*message_id);
    }
    record_background_content_failures(ctx, chunk, failures)
        .await
        .map_err(BodyChunkError::Fatal)?;

    // Attachment-only messages have no readable section to download; persist
    // their already-discovered metadata without fetching attachment bytes.
    let mut cached = persist_selective_batch(
        ctx,
        config.id,
        SelectivePersistGuard::Background(chunk.epoch()),
        metadata_only,
    )
    .await
    .map_err(BodyChunkError::Fatal)?;
    for (sections, items) in groups {
        let max_bytes = match config.provider {
            Provider::Microsoft => MAX_MICROSOFT_BATCH_BYTES,
            _ => MAX_SELECTIVE_BATCH_BYTES,
        };
        for batch in selective_fetch_batches(items, max_bytes) {
            // A priority reader, action, expunge, or UID reset may have changed
            // rows while plans were being discovered. Check again immediately
            // before constructing the UID set.
            let batch = revalidate_background_fetches(ctx, chunk.epoch(), batch)
                .await
                .map_err(BodyChunkError::Fatal)?;
            if batch.is_empty() {
                continue;
            }
            let uids: Vec<u32> = batch.iter().map(|item| item.uid).collect();
            let known: std::collections::HashMap<i64, (u32, crate::mime::MimePlan)> = batch
                .iter()
                .map(|item| (item.message_id, (item.uid, item.plan.clone())))
                .collect();
            let fetched = imap::fetch_content_sections_batch(session, &uids, &sections)
                .await
                .map_err(BodyChunkError::Reconnect)?;
            let mut by_uid: std::collections::HashMap<_, _> = fetched
                .into_iter()
                .map(|message| (message.uid, message.sections))
                .collect();
            let (decoded, batch_failures) = tokio::task::spawn_blocking(move || {
                let mut decoded = Vec::with_capacity(batch.len());
                let mut failures = Vec::new();
                for item in batch {
                    let message_id = item.message_id;
                    match by_uid
                        .remove(&item.uid)
                        .ok_or_else(|| {
                            CoreError::Imap(format!(
                                "server omitted selective content for UID {}",
                                item.uid
                            ))
                        })
                        .and_then(|sections| decode_selective_content(item, sections))
                    {
                        Ok(content) => decoded.push(content),
                        Err(error) => failures.push((message_id, error.to_string())),
                    }
                }
                (decoded, failures)
            })
            .await
            .map_err(|error| {
                BodyChunkError::Fatal(CoreError::Other(format!(
                    "content decode task failed: {error}"
                )))
            })?;
            // A stored plan that doesn't describe the message fails the same
            // way on every retry, so re-read the structure of what failed. A
            // message whose plan changed is fetched with the new one next
            // round instead of being recorded as a failure.
            let (refreshed, refresh_error) =
                match refresh_stale_plans(ctx, session, chunk.epoch(), &batch_failures, &known)
                    .await
                {
                    Ok(refreshed) => (refreshed, None),
                    Err(error) => (Default::default(), Some(error)),
                };
            let batch_failures: Vec<_> = batch_failures
                .into_iter()
                .filter(|(message_id, _)| !refreshed.contains(message_id))
                .collect();
            for (message_id, _) in &batch_failures {
                skip.lock().unwrap().insert(*message_id);
            }
            record_background_content_failures(ctx, chunk, batch_failures)
                .await
                .map_err(BodyChunkError::Fatal)?;
            cached += persist_selective_batch(
                ctx,
                config.id,
                SelectivePersistGuard::Background(chunk.epoch()),
                decoded,
            )
            .await
            .map_err(BodyChunkError::Fatal)?;
            if let Some(error) = refresh_error {
                return Err(BodyChunkError::Reconnect(error));
            }
        }
    }
    Ok(cached)
}

/// Re-read BODYSTRUCTURE for messages whose planned text sections couldn't be
/// fetched or decoded, and save every plan that changed. Returns the messages
/// whose plan was replaced. A row can hold the plan of another message with
/// the same Message-ID (seen in a database first synced by 0.2.45), and then
/// fails on every retry: Gmail refuses a section that doesn't exist, and a
/// container or image section doesn't decode as text.
async fn refresh_stale_plans(
    ctx: &SyncCtx,
    session: &mut Session,
    epoch: FolderEpoch,
    failures: &[(i64, String)],
    known: &std::collections::HashMap<i64, (u32, crate::mime::MimePlan)>,
) -> Result<std::collections::HashSet<i64>> {
    let uids: Vec<u32> = failures
        .iter()
        .filter_map(|(message_id, _)| known.get(message_id).map(|(uid, _)| *uid))
        .collect();
    if uids.is_empty() {
        return Ok(Default::default());
    }
    let discovered: std::collections::HashMap<u32, crate::mime::MimePlan> =
        imap::fetch_mime_plans_batch(session, &uids)
            .await?
            .into_iter()
            .map(|fetched| (fetched.uid, fetched.plan))
            .collect();
    let stale = stale_plans(failures, known, &discovered);
    if stale.is_empty() {
        return Ok(Default::default());
    }
    let refreshed = persist_refreshed_plans(ctx, epoch, stale).await?;
    tracing::info!(
        folder_id = epoch.id,
        count = refreshed.len(),
        "body backfill: replaced MIME plans that no longer match their messages"
    );
    Ok(refreshed)
}

/// The failed messages whose plan on the server differs from the stored one.
fn stale_plans(
    failures: &[(i64, String)],
    known: &std::collections::HashMap<i64, (u32, crate::mime::MimePlan)>,
    discovered: &std::collections::HashMap<u32, crate::mime::MimePlan>,
) -> Vec<(i64, u32, crate::mime::MimePlan)> {
    failures
        .iter()
        .filter_map(|(message_id, _)| {
            let (uid, stored) = known.get(message_id)?;
            let fresh = discovered.get(uid)?;
            (fresh.version == crate::mime::MIME_PLAN_VERSION && fresh != stored)
                .then(|| (*message_id, *uid, fresh.clone()))
        })
        .collect()
}

/// Store re-read plans for rows still at the same location, drop planned
/// attachment rows the new plan no longer lists, and clear the content
/// failure so the next background round fetches the message again.
async fn persist_refreshed_plans(
    ctx: &SyncCtx,
    epoch: FolderEpoch,
    stale: Vec<(i64, u32, crate::mime::MimePlan)>,
) -> Result<std::collections::HashSet<i64>> {
    ctx.db
        .write(move |conn| {
            let tx = conn.transaction()?;
            let mut refreshed = std::collections::HashSet::new();
            for (message_id, uid, plan) in stale {
                let Some(current) = current_body_row(&tx, message_id)? else {
                    continue;
                };
                if !is_current_background_row(&current, epoch, i64::from(uid)) {
                    continue;
                }
                repo::messages::set_mime_plan(&tx, message_id, Some(&plan))?;
                repo::messages::upsert_planned_attachments(&tx, message_id, &plan.attachments)?;
                repo::messages::retire_unplanned_attachments(&tx, message_id, &plan.attachments)?;
                repo::sync_failures::clear_content(&tx, message_id)?;
                refreshed.insert(message_id);
            }
            tx.commit()?;
            Ok(refreshed)
        })
        .await
}

/// Load persisted MIME plans in one DB call and discover legacy/null plans in
/// one lightweight BODYSTRUCTURE FETCH. Existing installations therefore avoid
/// two round trips per uncached message after migrating to selective caching.
async fn prepare_body_fetches(
    ctx: &SyncCtx,
    session: &mut Session,
    epoch: FolderEpoch,
    items: &[(i64, i64)],
) -> Result<(Vec<PlannedBodyFetch>, Vec<(i64, String)>)> {
    let rows = items.to_vec();
    let mut loaded = ctx
        .db
        .read(move |conn| {
            let mut result = Vec::with_capacity(rows.len());
            for (message_id, uid) in rows {
                let Some(current) = current_body_row(conn, message_id)? else {
                    continue;
                };
                // A priority reader, move, expunge, or UID reset may have
                // changed this message after the background queue was built.
                if !is_current_background_row(&current, epoch, uid) {
                    continue;
                }
                result.push((
                    message_id,
                    uid,
                    repo::messages::mime_plan(conn, message_id)?,
                ));
            }
            Ok(result)
        })
        .await?;

    for (_, _, plan) in &mut loaded {
        if plan
            .as_ref()
            .is_some_and(|plan| plan.version != crate::mime::MIME_PLAN_VERSION)
        {
            *plan = None;
        }
    }

    let missing_uids: Vec<u32> = loaded
        .iter()
        .filter_map(|(_, uid, plan)| plan.is_none().then(|| u32::try_from(*uid).ok()).flatten())
        .collect();
    if !missing_uids.is_empty() {
        let discovered: std::collections::HashMap<u32, crate::mime::MimePlan> =
            imap::fetch_mime_plans_batch(session, &missing_uids)
                .await?
                .into_iter()
                .filter_map(|fetched| {
                    (fetched.plan.version == crate::mime::MIME_PLAN_VERSION)
                        .then_some((fetched.uid, fetched.plan))
                })
                .collect();

        let mut to_persist = Vec::new();
        for (message_id, uid, plan) in &mut loaded {
            if plan.is_none()
                && let Ok(uid) = u32::try_from(*uid)
                && let Some(value) = discovered.get(&uid)
            {
                *plan = Some(value.clone());
                to_persist.push((*message_id, i64::from(uid), value.clone()));
            }
        }
        if !to_persist.is_empty() {
            ctx.db
                .write(move |conn| {
                    let tx = conn.transaction()?;
                    for (message_id, uid, plan) in to_persist {
                        let Some(current) = current_body_row(&tx, message_id)? else {
                            continue;
                        };
                        if !is_current_background_row(&current, epoch, uid) {
                            continue;
                        }
                        repo::messages::set_mime_plan(&tx, message_id, Some(&plan))?;
                        repo::messages::upsert_planned_attachments(
                            &tx,
                            message_id,
                            &plan.attachments,
                        )?;
                    }
                    tx.commit()?;
                    Ok(())
                })
                .await?;
        }
    }

    // Plan discovery is a network round trip. Re-check every row afterward so
    // moved, expunged, reset, or priority-claimed messages are silent skips.
    loaded = ctx
        .db
        .read(move |conn| {
            let mut current_rows = Vec::with_capacity(loaded.len());
            for (message_id, uid, plan) in loaded {
                let Some(current) = current_body_row(conn, message_id)? else {
                    continue;
                };
                if is_current_background_row(&current, epoch, uid) {
                    current_rows.push((message_id, uid, plan));
                }
            }
            Ok(current_rows)
        })
        .await?;

    let mut planned = Vec::with_capacity(loaded.len());
    let mut failures = Vec::new();
    for (message_id, uid, plan) in loaded {
        let Ok(uid) = u32::try_from(uid) else {
            failures.push((message_id, format!("invalid remote UID {uid}")));
            continue;
        };
        match plan {
            Some(plan) => planned.push(PlannedBodyFetch {
                message_id,
                uid,
                plan,
            }),
            None => failures.push((
                message_id,
                format!("server did not provide BODYSTRUCTURE for UID {uid}"),
            )),
        }
    }
    Ok((planned, failures))
}

/// Drop rows whose remote location or ownership changed while MIME plans were
/// being loaded. Missing rows are normal during concurrent expunge cleanup.
async fn revalidate_background_fetches(
    ctx: &SyncCtx,
    epoch: FolderEpoch,
    items: Vec<PlannedBodyFetch>,
) -> Result<Vec<PlannedBodyFetch>> {
    ctx.db
        .read(move |conn| {
            let mut current_items = Vec::with_capacity(items.len());
            for item in items {
                let Some(current) = current_body_row(conn, item.message_id)? else {
                    continue;
                };
                if is_current_background_row(&current, epoch, i64::from(item.uid)) {
                    current_items.push(item);
                }
            }
            Ok(current_items)
        })
        .await
}

/// Older selective caches kept body sections but did not save Reply-To.
async fn fetch_reply_to(
    ctx: &SyncCtx,
    config: &AccountConfig,
    session: &mut Session,
    message_id: i64,
) -> Result<()> {
    let (folder, uid) = ctx
        .db
        .read(move |conn| {
            let message = repo::messages::get_row(conn, message_id)?
                .ok_or_else(|| CoreError::NotFound("original message".into()))?;
            let (folder_id, uid) = message
                .folder_id
                .zip(message.uid)
                .ok_or_else(|| CoreError::NotFound("original message location".into()))?;
            let folder = repo::folders::get(conn, folder_id)?
                .ok_or_else(|| CoreError::NotFound("original folder".into()))?;
            Ok((folder, uid))
        })
        .await?;
    select_folder_for_remote_read(ctx, session, &folder).await?;
    let caps = session.server_caps().await?;
    let behavior = crate::provider::behavior_for(config.provider, &caps);
    let header =
        imap::fetch_headers_without_structure(session, &uid.to_string(), behavior.as_ref())
            .await?
            .into_iter()
            .find(|h| i64::from(h.uid) == uid && !h.header_bytes.is_empty())
            .ok_or_else(|| CoreError::NotFound("reply headers".into()))?;
    let parsed = crate::mime::parse_header_block(&header.header_bytes)?;
    ctx.db
        .write(move |conn| {
            let changed = conn.execute(
                "UPDATE messages SET reply_to_json=?2 WHERE id=?1 AND folder_id=?3 AND uid=?4
             AND EXISTS (SELECT 1 FROM folders f WHERE f.id=?3 AND f.uidvalidity IS ?5)",
                rusqlite::params![
                    message_id,
                    serde_json::to_string(&parsed.reply_to)?,
                    folder.id,
                    uid,
                    folder.uidvalidity
                ],
            )?;
            if changed == 0 {
                return Err(CoreError::NotFound("original message moved".into()));
            }
            Ok(())
        })
        .await
}

/// Priority fetch of a single message body (user opened it).
async fn fetch_one_body(
    ctx: &SyncCtx,
    config: &AccountConfig,
    session: &mut Session,
    message_id: i64,
) -> Result<()> {
    let claim = ctx
        .db
        .write(move |conn| claim_body_request(conn, message_id))
        .await?;
    let Some((folder, uid, row)) = claim else {
        return Ok(());
    };
    let result = async {
        select_folder_for_remote_read(ctx, session, &folder).await?;
        if !remote_location_is_current(ctx, message_id, (&folder).into(), i64::from(uid)).await? {
            return Err(CoreError::NotFound(
                "message location changed while opening".into(),
            ));
        }
        fetch_selective_content(ctx, config, session, message_id, &folder, uid).await
    }
    .await;
    release_body_requests(ctx, vec![(message_id, row)]).await;
    result
}

fn claim_body_request(
    conn: &mut rusqlite::Connection,
    id: i64,
) -> Result<Option<(Folder, u32, CurrentBodyRow)>> {
    let tx = conn.transaction()?;
    let row = current_body_row(&tx, id)?.ok_or_else(|| CoreError::NotFound("message".into()))?;
    if row.body_state == "cached" {
        return Ok(None);
    }
    let Some((folder_id, uid)) = row
        .folder_id
        .zip(row.uid.and_then(|uid| u32::try_from(uid).ok()))
    else {
        return Err(CoreError::NotFound("message remote location".into()));
    };
    let folder =
        repo::folders::get(&tx, folder_id)?.ok_or_else(|| CoreError::NotFound("folder".into()))?;
    // Forward may be the first read, before opening the thread has claimed its body.
    repo::messages::set_body_state(&tx, id, "fetching")?;
    tx.commit()?;
    Ok(Some((folder, uid, row)))
}

async fn record_content_failure(
    ctx: &SyncCtx,
    guard: SelectivePersistGuard,
    message_id: i64,
    uid: i64,
    error: &CoreError,
) {
    let _ = record_content_failures_for_location(
        ctx,
        vec![(message_id, error.to_string())],
        Some((guard, [(message_id, uid)].into_iter().collect())),
    )
    .await;
}

fn content_retry_delay_ms(previous_attempts: i64) -> i64 {
    (60_000_i64 * (1_i64 << previous_attempts.clamp(0, 6))).min(3_600_000)
}

async fn record_background_content_failures(
    ctx: &SyncCtx,
    chunk: &BodyChunk,
    failures: Vec<(i64, String)>,
) -> Result<()> {
    record_content_failures_for_location(
        ctx,
        failures,
        Some((
            SelectivePersistGuard::Background(chunk.epoch()),
            chunk.items.iter().copied().collect(),
        )),
    )
    .await
}

#[cfg(test)]
async fn record_content_failure_details(ctx: &SyncCtx, failures: Vec<(i64, String)>) -> Result<()> {
    record_content_failures_for_location(ctx, failures, None).await
}

async fn record_content_failures_for_location(
    ctx: &SyncCtx,
    failures: Vec<(i64, String)>,
    expected: Option<(SelectivePersistGuard, std::collections::HashMap<i64, i64>)>,
) -> Result<()> {
    if failures.is_empty() {
        return Ok(());
    }
    ctx.db
        .write(move |conn| {
            let tx = conn.transaction()?;
            for (message_id, detail) in failures {
                let Some(current) = current_body_row(&tx, message_id)? else {
                    continue;
                };
                if let Some((guard, identities)) = &expected
                    && !identities.get(&message_id).and_then(|uid| u32::try_from(*uid).ok()).is_some_and(|uid| can_persist_selective_content(&current, *guard, uid)) {
                        continue;
                    }
                if current.body_state == "cached" || current.folder_id.is_none() || current.uid.is_none() {
                    continue;
                }
                let attempts: i64 = tx.query_row(
                    "SELECT COALESCE((SELECT attempts FROM sync_failures WHERE stage = 'content' AND message_id = ?1), 0)",
                    [message_id], |row| row.get(0),
                )?;
                let delay = content_retry_delay_ms(attempts);
                repo::sync_failures::record_content(&tx, message_id, Some(now_ms() + delay), &detail)?;
                tracing::warn!(message_id, attempts = attempts + 1, retry_after_ms = delay, error = %detail, "body content deferred");
            }
            tx.commit()?;
            Ok(())
        })
        .await
}

fn attachment_only_content(item: PlannedBodyFetch) -> Result<DecodedSelectiveContent> {
    if item.plan.version != crate::mime::MIME_PLAN_VERSION
        || !item.plan.text_sections.is_empty()
        || item.plan.attachments.is_empty()
    {
        return Err(CoreError::Mime(
            "BODYSTRUCTURE contains no readable text sections".into(),
        ));
    }
    Ok(DecodedSelectiveContent {
        message_id: item.message_id,
        uid: item.uid,
        plan: item.plan,
        text_body: None,
        html_body: None,
        calendar_events: Vec::new(),
        snippet: String::new(),
    })
}

fn decode_selective_content(
    item: PlannedBodyFetch,
    fetched: Vec<imap::FetchedSection>,
) -> Result<DecodedSelectiveContent> {
    if item.plan.text_sections.is_empty() {
        return Err(CoreError::Mime(
            "BODYSTRUCTURE contains no readable text sections".into(),
        ));
    }
    let fetched_by_section: std::collections::HashMap<_, _> = fetched
        .into_iter()
        .map(|section| (section.section.clone(), section))
        .collect();
    let mut plain = Vec::new();
    let mut html = Vec::new();
    let mut calendar_events = Vec::new();
    for planned in &item.plan.text_sections {
        let Some(section) = fetched_by_section.get(&planned.section) else {
            // Outlook leaves out a part its BODYSTRUCTURE lists as 0 bytes
            // (the empty text part of a meeting invite, for one). There is
            // nothing to read in it, so it isn't a failure.
            if planned.size == 0 {
                continue;
            }
            return Err(CoreError::Imap(format!(
                "server omitted planned MIME section {}",
                planned.section
            )));
        };
        let decoded =
            crate::mime::decode_planned_text_section(planned, &section.mime_header, &section.body)?;
        match decoded.kind {
            crate::mime::TextSectionKind::Plain => plain.push(decoded.content),
            crate::mime::TextSectionKind::Html => html.push(decoded.content),
            crate::mime::TextSectionKind::Calendar => {
                calendar_events.extend(crate::calendar::parse_ics_guarded(&decoded.content))
            }
        }
    }

    let text_body = (!plain.is_empty()).then(|| plain.join("\n\n"));
    let html_body = (!html.is_empty()).then(|| html.join("\n"));
    let snippet = crate::mime::make_body_snippet(text_body.as_deref(), html_body.as_deref());
    Ok(DecodedSelectiveContent {
        message_id: item.message_id,
        uid: item.uid,
        plan: item.plan,
        text_body,
        html_body,
        calendar_events,
        snippet,
    })
}

/// Fetch only the MIME sections required to make a message readable and
/// searchable. Full raw MIME is a user-open fallback only; the background path
/// never downloads attachment bytes implicitly.
async fn fetch_selective_content(
    ctx: &SyncCtx,
    config: &AccountConfig,
    session: &mut Session,
    message_id: i64,
    folder: &Folder,
    uid: u32,
) -> Result<()> {
    let mut plan = ctx
        .db
        .read(move |conn| repo::messages::mime_plan(conn, message_id))
        .await?;

    // A newer schema may assign different semantics to these fields. Rebuild
    // an unsupported plan rather than interpreting it as version 1.
    if plan
        .as_ref()
        .is_some_and(|plan| plan.version != crate::mime::MIME_PLAN_VERSION)
    {
        plan = None;
    }

    if plan.is_none() {
        if !remote_location_is_current(ctx, message_id, folder.into(), i64::from(uid)).await? {
            return Err(CoreError::NotFound(
                "message remote location changed before MIME-plan fetch".into(),
            ));
        }
        let plans = match imap::fetch_mime_plans_batch(session, &[uid]).await {
            Ok(plans) => plans,
            Err(error) if imap::unparseable_response(&error).is_some() => {
                tracing::warn!(
                    message_id,
                    %error,
                    "BODYSTRUCTURE can't be parsed; using explicit-open full MIME fallback"
                );
                return open_fallback_after(ctx, config, session, message_id, folder, uid, &error)
                    .await;
            }
            Err(error) => return Err(error),
        };
        plan = plans
            .into_iter()
            .find(|fetched| fetched.uid == uid)
            .map(|fetched| fetched.plan);
        if let Some(discovered) = plan.as_ref() {
            let discovered = discovered.clone();
            let guard = SelectivePersistGuard::Priority(folder.into());
            ctx.db
                .write(move |conn| {
                    let tx = conn.transaction()?;
                    let Some(current) = current_body_row(&tx, message_id)? else {
                        return Ok(());
                    };
                    if !can_persist_selective_content(&current, guard, uid) {
                        return Ok(());
                    }
                    repo::messages::set_mime_plan(&tx, message_id, Some(&discovered))?;
                    repo::messages::upsert_planned_attachments(
                        &tx,
                        message_id,
                        &discovered.attachments,
                    )?;
                    tx.commit()?;
                    Ok(())
                })
                .await?;
        }
    }

    let Some(plan) = plan else {
        return fetch_full_open_fallback(ctx, config, session, message_id, folder, uid).await;
    };

    // Keep persistence errors distinct: only selective protocol/decode
    // failures are eligible for the user-open full-MIME fallback.
    let selective = async {
        if !remote_location_is_current(ctx, message_id, folder.into(), i64::from(uid)).await? {
            return Err(CoreError::NotFound(
                "message remote location changed before content fetch".into(),
            ));
        }
        let section_ids = plan.text_section_ids();
        let fetched = imap::fetch_content_sections(session, uid, &section_ids).await?;
        decode_selective_content(
            PlannedBodyFetch {
                message_id,
                uid,
                plan: plan.clone(),
            },
            fetched,
        )
    }
    .await;
    let content = match selective {
        Ok(content) => content,
        Err(error) => {
            tracing::warn!(
                message_id,
                error = %error,
                "selective content unavailable; using explicit-open full MIME fallback"
            );
            return open_fallback_after(ctx, config, session, message_id, folder, uid, &error)
                .await;
        }
    };
    persist_selective_batch(
        ctx,
        config.id,
        SelectivePersistGuard::Priority(folder.into()),
        vec![content],
    )
    .await
    .map(|_| ())
}

async fn fetch_full_open_fallback(
    ctx: &SyncCtx,
    config: &AccountConfig,
    session: &mut Session,
    message_id: i64,
    folder: &Folder,
    uid: u32,
) -> Result<()> {
    if !remote_location_is_current(ctx, message_id, folder.into(), i64::from(uid)).await? {
        return Err(CoreError::NotFound(
            "message remote location changed before full content fetch".into(),
        ));
    }
    let Some(raw) = imap::fetch_full(session, uid).await? else {
        return Err(CoreError::NotFound(format!("remote message UID {uid}")));
    };
    persist_body(
        ctx,
        config,
        message_id,
        uid,
        &raw,
        SelectivePersistGuard::Priority(folder.into()),
    )
    .await
}

/// [`fetch_full_open_fallback`] after a selective read failed with `error`. A
/// response the parser rejected leaves `session` unusable, so the fallback
/// then runs on a new one.
async fn open_fallback_after(
    ctx: &SyncCtx,
    config: &AccountConfig,
    session: &mut Session,
    message_id: i64,
    folder: &Folder,
    uid: u32,
    error: &CoreError,
) -> Result<()> {
    if imap::unparseable_response(error).is_some() {
        reopen_folder(ctx, config, session, folder).await?;
    }
    fetch_full_open_fallback(ctx, config, session, message_id, folder, uid).await
}

/// Largest message the background reads whole when the server's BODYSTRUCTURE
/// for it can't be parsed. Bigger ones wait until they're opened, so the
/// background never pulls large attachments.
const UNPARSEABLE_WHOLE_READ_MAX: i64 = 4 * 1024 * 1024;

/// Take a message out of the background queue whose BODYSTRUCTURE the IMAP
/// parser rejects (#101). It can't be read section by section, and left in the
/// queue it would fail its batch every round. A small one is read whole on the
/// fresh `session`; a large one, or one that still fails, goes in the failure
/// ledger and loads in full when opened. Returns whether `session` is usable.
async fn read_unparseable_body(
    ctx: &SyncCtx,
    config: &AccountConfig,
    session: &mut Session,
    chunk: &BodyChunk,
    message_id: i64,
    uid: i64,
) -> bool {
    let size = ctx
        .db
        .read(move |conn| Ok(repo::messages::get_row(conn, message_id)?.and_then(|row| row.size)))
        .await
        .ok()
        .flatten();
    let result = match (size, u32::try_from(uid)) {
        (Some(size), Ok(uid)) if size <= UNPARSEABLE_WHOLE_READ_MAX => {
            async {
                let mailbox = imap::select(session, &chunk.folder_name).await?;
                if mailbox.uid_validity != chunk.uid_validity {
                    return Err(CoreError::NotFound("folder UIDVALIDITY changed".into()));
                }
                if !remote_location_is_current(ctx, message_id, chunk.epoch(), i64::from(uid))
                    .await?
                {
                    return Ok(());
                }
                let Some(raw) = imap::fetch_full(session, uid).await? else {
                    return Err(CoreError::NotFound(format!("remote message UID {uid}")));
                };
                persist_body(
                    ctx,
                    config,
                    message_id,
                    uid,
                    &raw,
                    SelectivePersistGuard::Background(chunk.epoch()),
                )
                .await
            }
            .await
        }
        _ => Err(CoreError::Mime(
            "message structure can't be read; it loads in full when opened".into(),
        )),
    };
    let Err(error) = result else {
        return true;
    };
    tracing::warn!(message_id, %error, "body backfill: unparseable message set aside");
    // Protocol and network errors leave the session in an unknown state.
    let usable = !matches!(
        error,
        CoreError::Imap(_) | CoreError::Network(_) | CoreError::Offline
    );
    record_content_failure(
        ctx,
        SelectivePersistGuard::Background(chunk.epoch()),
        message_id,
        uid,
        &error,
    )
    .await;
    usable
}

async fn persist_selective_batch(
    ctx: &SyncCtx,
    account_id: i64,
    guard: SelectivePersistGuard,
    contents: Vec<DecodedSelectiveContent>,
) -> Result<u64> {
    if contents.is_empty() {
        return Ok(0);
    }
    let (thread_ids, count) = ctx
        .db
        .write(move |conn| {
            let tx = conn.transaction()?;
            let mut thread_ids = Vec::new();
            let mut count = 0u64;
            for content in contents {
                let message_id = content.message_id;
                let Some(current) = current_body_row(&tx, message_id)? else {
                    continue;
                };
                if !can_persist_selective_content(&current, guard, content.uid) {
                    continue;
                }
                repo::messages::set_mime_plan(&tx, message_id, Some(&content.plan))?;
                repo::messages::upsert_planned_attachments(
                    &tx,
                    message_id,
                    &content.plan.attachments,
                )?;
                repo::messages::store_body(
                    &tx,
                    message_id,
                    content.text_body.as_deref(),
                    content.html_body.as_deref(),
                    None,
                    content.plan.has_file_attachments(),
                    Some(&content.snippet),
                )?;
                repo::search::index_message(&tx, message_id)?;
                for event in &content.calendar_events {
                    repo::calendar::upsert(&tx, account_id, message_id, event)?;
                }
                let _ = repo::sync_failures::clear_content(&tx, message_id);
                if let Some(thread_id) =
                    repo::messages::get_row(&tx, message_id)?.and_then(|row| row.thread_id)
                    && !thread_ids.contains(&thread_id)
                {
                    thread_ids.push(thread_id);
                }
                count += 1;
            }
            for &thread_id in &thread_ids {
                repo::threads::recompute(&tx, thread_id)?;
            }
            tx.commit()?;
            Ok((thread_ids, count))
        })
        .await?;
    if !thread_ids.is_empty() {
        ctx.bus.emit(CoreEvent::MailUpdated { thread_ids });
    }
    Ok(count)
}

/// Parse one already-fetched raw message, persist it to disk + DB, and notify
/// the UI. Shared by the single-body path and the bulk backfill.
async fn persist_body(
    ctx: &SyncCtx,
    config: &AccountConfig,
    message_id: i64,
    uid: u32,
    raw: &[u8],
    guard: SelectivePersistGuard,
) -> Result<()> {
    let parsed = crate::mime::parse_message(raw)?;
    // Each fetch owns a separate file until its guarded DB transaction commits.
    // A cancelled or stale fetch cannot unlink a newer reader's raw message.
    let dir = ctx.paths.mail_dir(config.id);
    tokio::fs::create_dir_all(&dir).await?;
    let (file, staged) = tempfile::Builder::new()
        .prefix(&format!("{message_id}-"))
        .suffix(".eml")
        .tempfile_in(dir)?
        .into_parts();
    let mut file = tokio::fs::File::from_std(file);
    use tokio::io::AsyncWriteExt;
    file.write_all(&ctx.db.files().seal(raw)?).await?;
    file.flush().await?;
    drop(file);
    let path_str = staged.to_string_lossy().into_owned();
    // Parse invites here rather than on the DB writer thread.
    let calendar_events: Vec<crate::calendar::IcsEvent> = parsed
        .calendar_parts
        .iter()
        .flat_map(|ics| crate::calendar::parse_ics_guarded(ics))
        .collect();
    let config_id = config.id;
    let thread_id = ctx
        .db
        .write(move |conn| {
            let tx = conn.transaction()?;
            let Some(current) = current_body_row(&tx, message_id)? else {
                return Ok(None);
            };
            if !can_persist_selective_content(&current, guard, uid) {
                return Ok(None);
            }
            repo::messages::store_body(
                &tx,
                message_id,
                parsed.text.as_deref(),
                parsed.html.as_deref(),
                Some(&path_str),
                // Real files only, mirroring BODYSTRUCTURE's disposition check
                // and the message-card footer (both ignore inline images), so
                // the list paperclip stays consistent before and after backfill.
                parsed.attachments.iter().any(|a| !a.is_inline),
                Some(&parsed.snippet),
            )?;
            repo::messages::set_reply_to(&tx, message_id, &parsed.headers.reply_to)?;
            let atts: Vec<repo::messages::NewAttachment> = parsed
                .attachments
                .iter()
                .map(|a| repo::messages::NewAttachment {
                    message_id,
                    part_id: Some(a.part_id.as_str()),
                    filename: a.filename.as_deref(),
                    mime_type: a.mime_type.as_deref(),
                    size: Some(a.size),
                    content_id: a.content_id.as_deref(),
                    is_inline: a.is_inline,
                })
                .collect();
            repo::messages::replace_attachments(&tx, message_id, &atts)?;
            repo::search::index_message(&tx, message_id)?;
            for ev in &calendar_events {
                repo::calendar::upsert(&tx, config_id, message_id, ev)?;
            }
            let _ = repo::sync_failures::clear_content(&tx, message_id);
            let tid: Option<i64> =
                repo::messages::get_row(&tx, message_id)?.and_then(|r| r.thread_id);
            if let Some(tid) = tid {
                repo::threads::recompute(&tx, tid)?;
            }
            let path = staged.keep().map_err(|e| e.error)?;
            if let Err(error) = tx.commit() {
                let _ = std::fs::remove_file(path);
                return Err(error.into());
            }
            Ok(tid)
        })
        .await?;

    if let Some(tid) = thread_id {
        ctx.bus.emit(CoreEvent::MailUpdated {
            thread_ids: vec![tid],
        });
    }
    Ok(())
}

/// The sender-controlled Date header, unless it claims to be more than a day
/// after the server received the message (or after now, without one): a future-dated
/// message would otherwise sit on top of every list and decide its thread's
/// "newest message" for routing indefinitely. Falls back to INTERNALDATE.
fn sane_date_ms(header: Option<i64>, internal: Option<i64>, now: i64) -> i64 {
    const DAY_MS: i64 = 86_400_000;
    let ceiling = internal.unwrap_or(now) + DAY_MS;
    match header {
        Some(d) if d <= ceiling => d,
        _ => internal.unwrap_or(now),
    }
}

#[cfg(test)]
mod date_tests {
    use super::sane_date_ms;

    #[test]
    fn future_date_headers_fall_back_to_internaldate() {
        let day = 86_400_000;
        let recv = 10 * day;
        assert_eq!(sane_date_ms(Some(recv - 5), Some(recv), 0), recv - 5);
        assert_eq!(
            sane_date_ms(Some(recv + day / 2), Some(recv), 0),
            recv + day / 2
        );
        assert_eq!(sane_date_ms(Some(recv + 400 * day), Some(recv), 0), recv);
        assert_eq!(sane_date_ms(None, Some(recv), 0), recv);
        assert_eq!(sane_date_ms(Some(99 * day), None, recv), recv);
    }
}
