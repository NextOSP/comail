//! One server and three copies that go offline, lose answers and repeat
//! themselves. In the end all four hold the same mailbox, and everything a
//! person did happened exactly once.

use async_trait::async_trait;
use comail_api::OpenUrl;
use comail_api::replica::{Replica, SyncError, Transport, TransportError};
use comail_api::server::SyncServer;
use comail_core::accounts::credentials::{CredentialStore, Credentials};
use comail_core::config::Paths;
use comail_core::error::Result;
use comail_core::models::now_ms;
use comail_core::replication::{copy, feed};
use comail_core::{Core, CoreOptions, SyncRole};
use comail_protocol::blob::BlobId;
use comail_protocol::error::{ApiError, ErrorCode};
use comail_protocol::info::ServerInfo;
use comail_protocol::ops::{OpsReply, OpsRequest};
use comail_protocol::sync::SyncPage;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::{Arc, Mutex};

const DAY: i64 = 86_400_000;

struct NoSecrets;
impl CredentialStore for NoSecrets {
    fn store(&self, _: &str, _: &str) -> Result<()> {
        Ok(())
    }
    fn load(&self, _: &str) -> Result<Option<String>> {
        Ok(None)
    }
    fn delete(&self, _: &str) -> Result<()> {
        Ok(())
    }
}

async fn start(dir: &Path, role: SyncRole, restored: bool) -> Core {
    Core::start_with(
        Paths::for_tests(dir),
        CoreOptions {
            credentials: Credentials::new(NoSecrets),
            local_embeddings: false,
            mcp_server: false,
            role,
            restored,
            ..Default::default()
        },
    )
    .await
    .unwrap()
}

/// A mailbox with some conversations, made before the server knew of syncing.
async fn seed(dir: &Path) {
    let core = start(dir, SyncRole::Standalone, false).await;
    core.db
        .write(|c| {
            c.execute_batch(
                "INSERT INTO accounts (id, email, display_name, provider, auth_kind, username, imap_host,
                                       imap_port, smtp_host, smtp_port, created_at)
                 VALUES (1, 'me@test.dev', 'Me', 'imap', 'password', 'me@test.dev', 'localhost', 993,
                         'localhost', 587, 0);
                 INSERT INTO folders (id, account_id, imap_name, role) VALUES
                     (1, 1, 'INBOX', 'inbox'), (2, 1, 'Archive', 'archive'),
                     (3, 1, 'Trash', 'trash'), (4, 1, 'Drafts', 'drafts'), (5, 1, 'Sent', 'sent');
                 INSERT INTO snippets (id, name, body_text) VALUES (1, 'hi', 'Hello');",
            )?;
            for id in 1..=8 {
                c.execute_batch(&format!(
                    "INSERT INTO threads (id, account_id, subject_norm, last_message_at)
                         VALUES ({id}, 1, 'topic {id}', {id}000);
                     INSERT INTO messages (id, account_id, thread_id, folder_id, uid, message_id,
                                           subject, from_addr, date, body_state)
                         VALUES ({id}, 1, {id}, 1, {id}, '<{id}@test.dev>', 'Topic {id}',
                                 'friend{id}@test.dev', {id}000, 'cached');
                     INSERT INTO message_bodies (message_id, text_body) VALUES ({id}, 'body {id}');"
                ))?;
                comail_core::db::repo::search::index_message(c, id)?;
                comail_core::db::repo::threads::recompute(c, id)?;
            }
            Ok(())
        })
        .await
        .unwrap();
    core.shutdown(std::time::Duration::from_secs(1)).await;
}

/// A connection that fails as told.
struct Line {
    /// `None` while the server is down.
    server: Mutex<Option<Arc<SyncServer>>>,
    state: Mutex<LineState>,
}

struct LineState {
    rng: StdRng,
    /// Of 100 requests, how many are lost on the way, and how many answers.
    lost: u32,
    /// Requests that reached the server, to be repeated later out of order.
    old: Vec<OpsRequest>,
    /// Answer that nothing is backed up yet.
    keep_all: bool,
    /// Run the commands only the server can. Otherwise they find no server.
    answers: bool,
    server_id: String,
}

enum Fate {
    Arrives,
    Lost,
    AnswerLost,
}

impl Line {
    fn fate(&self) -> Fate {
        let mut s = self.state.lock().unwrap();
        let lost = s.lost;
        match s.rng.random_range(0..100) {
            n if n < lost => Fate::Lost,
            n if n < lost * 2 => Fate::AnswerLost,
            _ => Fate::Arrives,
        }
    }

    fn server(&self) -> Arc<SyncServer> {
        self.server.lock().unwrap().clone().unwrap()
    }

    fn keep_all(&self) {
        self.state.lock().unwrap().keep_all = true;
    }

    fn replace_server(&self, server: Option<Arc<SyncServer>>) {
        *self.server.lock().unwrap() = server;
    }

    fn set_lost(&self, lost: u32) {
        self.state.lock().unwrap().lost = lost;
    }
}

fn internal(e: comail_core::error::CoreError) -> TransportError {
    panic!("the server failed: {e}")
}

#[async_trait]
impl Transport for Line {
    async fn info(&self) -> std::result::Result<ServerInfo, TransportError> {
        Ok(ServerInfo {
            server_id: self.state.lock().unwrap().server_id.clone(),
            protocol_min: 1,
            protocol_max: 1,
            version: "test".into(),
            needs_setup: false,
            now: now_ms(),
        })
    }

    async fn sync(
        &self,
        epoch: Option<&str>,
        cursor: Option<i64>,
        body_days: Option<i64>,
    ) -> std::result::Result<SyncPage, TransportError> {
        if !matches!(self.fate(), Fate::Arrives) {
            return Err(TransportError::Unreachable);
        }
        let limit = self.state.lock().unwrap().rng.random_range(1..40);
        let request = feed::PageRequest {
            epoch: epoch.map(Into::into),
            cursor,
            limit: Some(limit),
            body_days,
        };
        self.server()
            .page(request)
            .await
            .map_err(internal)?
            .ok_or_else(|| TransportError::Refused(ApiError::new(ErrorCode::Reset, "start over")))
    }

    async fn ops(&self, request: &OpsRequest) -> std::result::Result<OpsReply, TransportError> {
        // What travels is JSON.
        let request: OpsRequest =
            serde_json::from_str(&serde_json::to_string(request).unwrap()).unwrap();
        let fate = self.fate();
        if matches!(fate, Fate::Lost) {
            return Err(TransportError::Unreachable);
        }
        let repeat = {
            let mut s = self.state.lock().unwrap();
            s.old.push(request.clone());
            let n = s.old.len();
            (s.rng.random_range(0..4) == 0).then(|| {
                let i = s.rng.random_range(0..n);
                s.old[i].clone()
            })
        };
        // A copy of an earlier request arrives late.
        if let Some(old) = repeat {
            self.server().apply(old).await.map_err(internal)?;
        }
        let mut reply = self.server().apply(request).await.map_err(internal)?;
        if self.state.lock().unwrap().keep_all {
            reply.backed_up_seq = Some(0);
        }
        match fate {
            Fate::Arrives => {
                Ok(serde_json::from_str(&serde_json::to_string(&reply).unwrap()).unwrap())
            }
            _ => Err(TransportError::Unreachable),
        }
    }

    async fn put_blob(
        &self,
        id: &BlobId,
        bytes: Vec<u8>,
    ) -> std::result::Result<(), TransportError> {
        assert!(self.server().core().store_blob(id, &bytes).await.unwrap());
        Ok(())
    }

    async fn get_blob(&self, id: &BlobId) -> std::result::Result<Vec<u8>, TransportError> {
        Ok(self.server().core().blob_bytes(id).await.unwrap())
    }

    async fn attachment(&self, id: i64) -> std::result::Result<Vec<u8>, TransportError> {
        Ok(self.server().core().attachment_bytes(id).await.unwrap())
    }

    async fn rpc(
        &self,
        command: &str,
        args: &Value,
        open_url: OpenUrl,
    ) -> std::result::Result<std::result::Result<String, String>, TransportError> {
        if !self.state.lock().unwrap().answers {
            return Err(TransportError::Unreachable);
        }
        Ok(comail_api::dispatch(self.server().core(), command, args, open_url).await)
    }
}

struct World {
    _dir: tempfile::TempDir,
    server: Arc<SyncServer>,
    lines: Vec<Arc<Line>>,
    copies: Vec<Replica>,
}

async fn world(seed_value: u64, copies: usize) -> World {
    let dir = tempfile::tempdir().unwrap();
    seed(&dir.path().join("server")).await;
    let core = start(&dir.path().join("server"), SyncRole::Server, false).await;
    let server = Arc::new(SyncServer::new(core, None));
    let mut world = World {
        server: server.clone(),
        lines: Vec::new(),
        copies: Vec::new(),
        _dir: dir,
    };
    for n in 0..copies {
        let line = Arc::new(Line {
            server: Mutex::new(Some(server.clone())),
            state: Mutex::new(LineState {
                rng: StdRng::seed_from_u64(seed_value * 10 + n as u64),
                lost: 0,
                old: Vec::new(),
                keep_all: false,
                answers: false,
                server_id: "home".into(),
            }),
        });
        let core = start(
            &world._dir.path().join(format!("copy {n}")),
            SyncRole::Replica,
            false,
        )
        .await;
        world.copies.push(Replica::new(core, line.clone(), None));
        world.lines.push(line);
        world.copies[n].sync().await.unwrap();
    }
    world
}

async fn call(copy: &Replica, command: &str, args: Value) -> std::result::Result<Value, String> {
    copy.dispatch(command, &args, Box::new(|_| {}))
        .await
        .map(|r| serde_json::from_str(&r).unwrap())
}

/// A change made on the server itself. It may be refused, as anywhere.
async fn on_server(server: &SyncServer, command: &str, args: Value) {
    let _ = comail_api::dispatch(server.core(), command, &args, Box::new(|_| {})).await;
}

fn draft(id: Option<i64>, subject: &str, files: Value) -> Value {
    json!({ "args": {
        "draftId": id, "accountId": 1, "to": [{ "email": "to@test.dev" }], "cc": [], "bcc": [],
        "subject": subject, "bodyText": subject, "mode": "new", "attachments": files,
    }})
}

async fn count(core: &Core, sql: &'static str) -> i64 {
    core.db
        .read(move |c| Ok(c.query_row(sql, [], |r| r.get(0))?))
        .await
        .unwrap()
}

async fn assert_same(world: &World, context: &str) {
    let expected = world
        .server
        .core()
        .db
        .read(|c| copy::snapshot(c))
        .await
        .unwrap();
    for (n, copy) in world.copies.iter().enumerate() {
        let got = copy.core().db.read(|c| copy::snapshot(c)).await.unwrap();
        let missing: Vec<_> = expected.iter().filter(|r| !got.contains(r)).collect();
        let extra: Vec<_> = got.iter().filter(|r| !expected.contains(r)).collect();
        assert!(
            missing.is_empty() && extra.is_empty(),
            "{context}, copy {n}\nmissing: {missing:#?}\nextra: {extra:#?}"
        );
        for table in ["sync_shadow", "sync_touched"] {
            let left: i64 = copy
                .core()
                .db
                .read(move |c| {
                    Ok(c.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))?)
                })
                .await
                .unwrap();
            assert_eq!(left, 0, "{context}, copy {n}: {table} keeps rows");
        }
        assert_eq!(
            count(copy.core(), "SELECT COUNT(*) FROM messages_fts").await,
            count(copy.core(), "SELECT COUNT(*) FROM messages").await,
            "{context}, copy {n}: search index"
        );
    }
}

/// What the test did, to compare with what happened.
#[derive(Default)]
struct Done {
    snippets: i64,
    events: Vec<String>,
    subjects: Vec<String>,
}

async fn act(copy: &Replica, rng: &mut StdRng, step: usize, who: usize, done: &mut Done) {
    let thread = rng.random_range(1..=8);
    let simple = |kind: &str| json!({ "args": { "kind": kind, "threadIds": [thread] } });
    let (ids, sends): (Vec<i64>, Vec<i64>) = copy
        .core()
        .db
        .read(|c| {
            let list = |sql: &str| -> rusqlite::Result<Vec<i64>> {
                c.prepare(sql)?.query_map([], |r| r.get(0))?.collect()
            };
            Ok((
                list("SELECT id FROM messages WHERE is_draft = 1 ORDER BY id")?,
                list("SELECT id FROM pending_actions WHERE kind = 'send' AND state = 'pending'")?,
            ))
        })
        .await
        .unwrap();
    let pick = |rng: &mut StdRng, from: &[i64]| {
        (!from.is_empty()).then(|| from[rng.random_range(0..from.len())])
    };
    // Refusals are fine: the choice may make no sense in the present state.
    let _ = match rng.random_range(0..16) {
        0 => call(copy, "perform_action", simple("star")).await,
        1 => call(copy, "perform_action", simple("mark_read")).await,
        2 => call(copy, "perform_action", simple("archive")).await,
        3 => call(copy, "perform_action", simple("trash")).await,
        4 => {
            let wake = now_ms() + DAY;
            let args = json!({ "args": { "kind": "snooze", "threadIds": [thread],
                                         "params": { "wakeAt": wake } } });
            call(copy, "perform_action", args).await
        }
        5 | 6 => {
            let subject = format!("new {who}.{step}");
            let reply = call(copy, "save_draft", draft(None, &subject, json!([]))).await;
            reply.as_ref().unwrap();
            done.subjects.push(subject);
            reply
        }
        7 | 8 => match pick(rng, &ids) {
            Some(id) => {
                let subject = format!("edit {who}.{step}");
                call(copy, "save_draft", draft(Some(id), &subject, json!([]))).await
            }
            None => return,
        },
        9 | 10 => match pick(rng, &ids) {
            Some(id) => {
                let at = now_ms() + 30 * DAY;
                call(
                    copy,
                    "queue_send",
                    json!({ "args": { "draftId": id, "sendAt": at } }),
                )
                .await
            }
            None => return,
        },
        11 => match pick(rng, &sends) {
            Some(id) => call(copy, "cancel_send", json!({ "actionId": id })).await,
            None => return,
        },
        12 => match pick(rng, &ids) {
            Some(id) => call(copy, "delete_draft", json!({ "draftId": id })).await,
            None => return,
        },
        13 => call(copy, "undo_last", Value::Null).await,
        14 => {
            done.snippets += 1;
            let reply = call(copy, "use_snippet", json!({ "snippetId": 1 })).await;
            reply.as_ref().unwrap();
            reply
        }
        _ => {
            let summary = format!("event {who}.{step}");
            let args = json!({ "args": { "accountId": 1, "summary": summary,
                "startsAt": now_ms() + DAY, "endsAt": now_ms() + 2 * DAY } });
            let reply = call(copy, "create_event", args).await;
            reply.as_ref().unwrap();
            done.events.push(summary);
            reply
        }
    };
}

async fn settle(world: &World) {
    for line in &world.lines {
        line.set_lost(0);
    }
    for _ in 0..2 {
        for copy in &world.copies {
            copy.sync().await.unwrap();
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn copies_converge_and_each_change_happens_once() {
    let only: Option<u64> = std::env::var("SYNC_SEED").ok().and_then(|s| s.parse().ok());
    for seed_value in only.map_or(1..13, |s| s..s + 1) {
        let mut rng = StdRng::seed_from_u64(seed_value);
        let world = world(seed_value, 3).await;
        let mut done = Done::default();
        for step in 0..70 {
            let who = rng.random_range(0..3);
            match rng.random_range(0..10) {
                // Mostly work, sometimes an exchange over a bad line.
                0..7 => act(&world.copies[who], &mut rng, step, who, &mut done).await,
                7 | 8 => {
                    world.lines[who].set_lost(rng.random_range(0..45));
                    match world.copies[who].sync().await {
                        Ok(_) | Err(SyncError::Transport(TransportError::Unreachable)) => {}
                        Err(e) => panic!("seed {seed_value}, step {step}: {e:?}"),
                    }
                }
                // The server receives mail of its own.
                _ => {
                    let thread: i64 = rng.random_range(1..=8);
                    let kind = ["mark_unread", "unarchive", "unstar"][rng.random_range(0..3)];
                    on_server(
                        &world.server,
                        "perform_action",
                        json!({ "args": { "kind": kind, "threadIds": [thread] } }),
                    )
                    .await;
                }
            }
        }
        settle(&world).await;
        let context = format!("seed {seed_value}");
        assert_same(&world, &context).await;

        let server = world.server.core();
        assert_eq!(
            count(server, "SELECT usage_count FROM snippets WHERE id = 1").await,
            done.snippets,
            "{context}: snippet uses"
        );
        let mut events: Vec<String> = server
            .db
            .read(|c| {
                Ok(c.prepare("SELECT summary FROM calendar_events")?
                    .query_map([], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?)
            })
            .await
            .unwrap();
        events.sort();
        done.events.sort();
        assert_eq!(events, done.events, "{context}: events");
        // No draft is on its way out twice.
        assert_eq!(
            count(
                server,
                "SELECT COUNT(*) FROM (SELECT 1 FROM pending_actions
                 WHERE kind = 'send' AND state = 'pending' GROUP BY message_id HAVING COUNT(*) > 1)"
            )
            .await,
            0,
            "{context}: double sends"
        );
        assert_eq!(
            count(
                server,
                "SELECT COUNT(*) FROM (SELECT 1 FROM messages WHERE is_draft = 1
                 GROUP BY subject HAVING COUNT(*) > 1)"
            )
            .await,
            0,
            "{context}: a draft was saved twice"
        );
    }
}

async fn subjects(core: &Core) -> Vec<String> {
    core.db
        .read(|c| {
            Ok(
                c.prepare("SELECT subject FROM messages WHERE is_draft = 1 ORDER BY subject")?
                    .query_map([], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?,
            )
        })
        .await
        .unwrap()
}

/// The next ops of a copy, as it would send them.
async fn next_request(copy: &Replica) -> OpsRequest {
    copy.core()
        .db
        .write(|c| {
            Ok(OpsRequest {
                replica: copy::replica_id(c)?,
                ops: copy::take(c, 100)?,
            })
        })
        .await
        .unwrap()
}

const SENDS: &str =
    "SELECT COUNT(*) FROM pending_actions WHERE kind = 'send' AND state = 'pending'";

async fn save(copy: &Replica, id: Option<i64>, subject: &str) -> i64 {
    call(copy, "save_draft", draft(id, subject, json!([])))
        .await
        .unwrap()["draftId"]
        .as_i64()
        .unwrap()
}

async fn send(copy: &Replica, id: i64, at: i64) -> std::result::Result<Value, String> {
    call(
        copy,
        "queue_send",
        json!({ "args": { "draftId": id, "sendAt": at } }),
    )
    .await
}

#[tokio::test]
async fn an_offline_message_is_sent_once_although_every_answer_was_lost() {
    let w = world(100, 1).await;
    let a = &w.copies[0];
    let id = save(a, None, "offline").await;
    assert!(id < 0, "a draft made here has a local id");
    // The interface goes on using the id it was given.
    save(a, Some(id), "offline, edited").await;
    send(a, id, now_ms() + DAY).await.unwrap();
    assert_eq!(count(w.server.core(), SENDS).await, 0);

    // The server gets it several times, and the answers never arrive.
    let request = next_request(a).await;
    assert_eq!(request.ops.len(), 3);
    let first = w.server.apply(request.clone()).await.unwrap();
    for _ in 0..3 {
        assert_eq!(w.server.apply(request.clone()).await.unwrap(), first);
    }
    let outcome = a.sync().await.unwrap();
    assert!(outcome.refused.is_empty() && outcome.copies.is_empty());
    assert_eq!(count(w.server.core(), SENDS).await, 1);
    assert_same(&w, "after the answers were lost").await;
    // The old id still finds it.
    let there = call(a, "get_draft", json!({ "draftId": id }))
        .await
        .unwrap();
    assert_eq!(there["subject"], "offline, edited");

    // The same id for something else is refused, not applied.
    let mut other = request.clone();
    other.ops[0].args["args"]["subject"] = "another".into();
    let reply = w.server.apply(other).await.unwrap();
    assert_eq!(reply.results[0].error.as_ref().unwrap().code, "op_reused");
    assert_eq!(subjects(w.server.core()).await, ["offline, edited"]);
}

#[tokio::test]
async fn a_draft_edited_on_two_devices_keeps_both_versions() {
    let w = world(101, 2).await;
    let (a, b) = (&w.copies[0], &w.copies[1]);
    save(a, None, "first").await;
    a.sync().await.unwrap();
    b.sync().await.unwrap();
    let id = count(b.core(), "SELECT id FROM messages WHERE is_draft = 1").await;
    for copy in [a, b] {
        call(copy, "get_draft", json!({ "draftId": id }))
            .await
            .unwrap();
    }
    save(a, Some(id), "from a").await;
    save(b, Some(id), "from b").await;
    a.sync().await.unwrap();
    let outcome = b.sync().await.unwrap();
    assert_eq!(outcome.copies.len(), 1);
    assert_eq!(outcome.copies[0].0, id);
    // b's composer is still open and saves again: into its copy, not a third.
    save(b, Some(id), "from b, more").await;
    b.sync().await.unwrap();
    a.sync().await.unwrap();
    assert_eq!(subjects(w.server.core()).await, ["from a", "from b, more"]);
    assert_same(&w, "after both edits").await;
}

#[tokio::test]
async fn a_message_changed_elsewhere_is_not_sent_unseen() {
    let w = world(102, 2).await;
    let (a, b) = (&w.copies[0], &w.copies[1]);
    save(a, None, "hello").await;
    a.sync().await.unwrap();
    b.sync().await.unwrap();
    let id = count(b.core(), "SELECT id FROM messages WHERE is_draft = 1").await;
    save(a, Some(id), "not ready yet").await;
    a.sync().await.unwrap();
    send(b, id, now_ms() + DAY).await.unwrap();
    let outcome = b.sync().await.unwrap();
    assert_eq!(outcome.refused[0].code, "draft_changed");
    a.sync().await.unwrap();
    assert_eq!(count(w.server.core(), SENDS).await, 0);
    assert_same(&w, "after the refusal").await;
}

#[tokio::test]
async fn text_written_into_a_draft_deleted_elsewhere_is_kept() {
    let w = world(104, 2).await;
    let (a, b) = (&w.copies[0], &w.copies[1]);
    save(a, None, "first").await;
    a.sync().await.unwrap();
    b.sync().await.unwrap();
    let id = count(b.core(), "SELECT id FROM messages WHERE is_draft = 1").await;
    call(a, "delete_draft", json!({ "draftId": id }))
        .await
        .unwrap();
    a.sync().await.unwrap();
    // b doesn't know yet, and its composer saves twice.
    save(b, Some(id), "written on b").await;
    save(b, Some(id), "written on b, more").await;
    b.sync().await.unwrap();
    b.sync().await.unwrap();
    // Still open there.
    save(b, Some(id), "written on b, the end").await;
    b.sync().await.unwrap();
    a.sync().await.unwrap();
    assert_eq!(subjects(w.server.core()).await, ["written on b, the end"]);
    assert_same(&w, "after the edits").await;
}

#[tokio::test]
async fn new_mail_is_announced_on_a_copy_once() {
    const ANNOUNCED: &str = "SELECT COUNT(*) FROM notification_outbox";
    let w = world(105, 1).await;
    let a = &w.copies[0];
    assert_eq!(
        count(a.core(), ANNOUNCED).await,
        0,
        "the first pull is old mail"
    );
    w.server
        .core()
        .db
        .write(|c| {
            let now = now_ms();
            // Two unread messages in one conversation, one already read, one
            // from last week, and one of the person's own.
            for (id, thread, read, outgoing, when) in [
                (101, 1, 0, 0, now),
                (102, 1, 0, 0, now),
                (103, 2, 1, 0, now),
                (104, 3, 0, 0, now - 7 * DAY),
                (105, 4, 0, 1, now),
            ] {
                c.execute(
                    "INSERT INTO messages (id, account_id, thread_id, folder_id, uid, message_id,
                                           subject, from_addr, date, internal_date, body_state,
                                           is_read, is_outgoing)
                     VALUES (?1, 1, ?2, 1, ?1, ?1, 'new', 'friend@test.dev', ?5, ?5, 'cached',
                             ?3, ?4)",
                    rusqlite::params![id, thread, read, outgoing, when],
                )?;
            }
            Ok(())
        })
        .await
        .unwrap();
    a.sync().await.unwrap();
    assert_eq!(count(a.core(), ANNOUNCED).await, 1);
    // A later change of the same message is no news.
    w.server
        .core()
        .db
        .write(|c| Ok(c.execute("UPDATE messages SET snippet = 'x' WHERE id = 101", [])?))
        .await
        .unwrap();
    a.sync().await.unwrap();
    assert_eq!(count(a.core(), ANNOUNCED).await, 1);
}

#[tokio::test]
async fn both_devices_send_the_same_draft_and_it_goes_out_once() {
    let w = world(103, 2).await;
    let (a, b) = (&w.copies[0], &w.copies[1]);
    save(a, None, "hello").await;
    a.sync().await.unwrap();
    b.sync().await.unwrap();
    let id = count(b.core(), "SELECT id FROM messages WHERE is_draft = 1").await;
    send(a, id, now_ms() + DAY).await.unwrap();
    send(b, id, now_ms() + DAY).await.unwrap();
    a.sync().await.unwrap();
    b.sync().await.unwrap();
    a.sync().await.unwrap();
    assert_eq!(count(w.server.core(), SENDS).await, 1);
    assert_same(&w, "after two sends").await;
}

#[tokio::test]
async fn a_send_cancelled_before_the_server_heard_of_it_never_leaves() {
    let w = world(104, 1).await;
    let a = &w.copies[0];
    let id = save(a, None, "oops").await;
    // Its time has already passed when the server is reached.
    let sent = send(a, id, now_ms() + 1).await.unwrap();
    let cancelled = call(a, "cancel_send", json!({ "actionId": sent["actionId"] })).await;
    assert_eq!(cancelled.unwrap()["cancelled"], true);
    let request = next_request(a).await;
    let commands: Vec<_> = request.ops.iter().map(|o| o.command.as_str()).collect();
    assert_eq!(commands, ["save_draft"]);
    a.sync().await.unwrap();
    assert_eq!(count(w.server.core(), SENDS).await, 0);
    assert_same(&w, "after the cancel").await;

    // The same through undo.
    send(a, id, now_ms() + 1).await.unwrap();
    call(a, "undo_last", Value::Null).await.unwrap();
    let left = a.core().db.read(|c| copy::waiting(c)).await.unwrap();
    assert_eq!(left, 0, "nothing is left to say");
}

#[tokio::test]
async fn a_message_that_reaches_the_server_late_says_so() {
    let w = world(105, 1).await;
    let a = &w.copies[0];
    let id = save(a, None, "late").await;
    send(a, id, now_ms() - 10 * 60_000).await.unwrap();
    let request = next_request(a).await;
    let reply = w.server.apply(request).await.unwrap();
    assert!(reply.results[1].late);
    assert_eq!(count(w.server.core(), SENDS).await, 1);
}

#[tokio::test]
async fn undo_takes_back_what_an_op_did_on_the_server() {
    let w = world(106, 1).await;
    let a = &w.copies[0];
    let star = json!({ "args": { "kind": "star", "threadIds": [3, 4] } });
    call(a, "perform_action", star).await.unwrap();
    call(a, "undo_last", Value::Null).await.unwrap();
    a.sync().await.unwrap();
    assert_eq!(
        count(
            w.server.core(),
            "SELECT COUNT(*) FROM messages WHERE is_starred = 1"
        )
        .await,
        0
    );
    assert_same(&w, "after the undo").await;
}

#[tokio::test]
async fn settings_merge_one_by_one_and_the_latest_wins() {
    let w = world(107, 2).await;
    let (a, b) = (&w.copies[0], &w.copies[1]);
    let set = async |copy: &Replica, name: &str, value: Value| {
        let mut all = serde_json::to_value(copy.core().get_settings().await.unwrap()).unwrap();
        assert!(all.get(name).is_some(), "{name} is a setting");
        all[name] = value;
        call(copy, "set_settings", json!({ "settings": all }))
            .await
            .unwrap();
        // Two changes in the same millisecond have no order.
        tokio::time::sleep(std::time::Duration::from_millis(3)).await;
    };
    set(a, "undoSendSeconds", json!(20)).await;
    set(b, "undoSendSeconds", json!(30)).await;
    set(a, "msClientId", json!("app")).await;
    set(a, "msClientSecret", json!("hush")).await;
    set(a, "zoomPercent", json!(150)).await;
    // The later change arrives first.
    b.sync().await.unwrap();
    a.sync().await.unwrap();
    b.sync().await.unwrap();
    let get = async |core: &Core| serde_json::to_value(core.get_settings().await.unwrap()).unwrap();
    let (server, at_a, at_b) = (
        get(w.server.core()).await,
        get(a.core()).await,
        get(b.core()).await,
    );
    for all in [&server, &at_a, &at_b] {
        assert_eq!(all["undoSendSeconds"], 30);
        assert_eq!(all["msClientId"], "app");
    }
    assert_eq!(server["msClientSecret"], "hush", "a secret goes up");
    assert_ne!(at_b["msClientSecret"], "hush", "and never comes down");
    assert_eq!(at_a["zoomPercent"], 150);
    assert_ne!(server["zoomPercent"], 150, "zoom belongs to the device");
    assert_same(&w, "after the settings").await;
}

#[tokio::test]
async fn files_of_an_offline_draft_reach_the_server() {
    let w = world(108, 2).await;
    let (a, b) = (&w.copies[0], &w.copies[1]);
    let picked = w._dir.path().join("report.pdf");
    std::fs::write(&picked, b"numbers").unwrap();
    let files = json!([{ "filePath": picked, "filename": "report.pdf" }]);
    call(a, "save_draft", draft(None, "with a file", files))
        .await
        .unwrap();
    // What was sent is what was picked, whatever becomes of the original.
    std::fs::write(&picked, b"changed").unwrap();
    a.sync().await.unwrap();
    b.sync().await.unwrap();
    assert_same(&w, "after the upload").await;

    // Another device edits the draft without having the file.
    let id = count(b.core(), "SELECT id FROM messages WHERE is_draft = 1").await;
    let there = call(b, "get_draft", json!({ "draftId": id }))
        .await
        .unwrap();
    let mut args = there.clone();
    args["draftId"] = id.into();
    args["subject"] = "still with a file".into();
    call(b, "save_draft", json!({ "args": args }))
        .await
        .unwrap();
    b.sync().await.unwrap();
    let kept: String = w
        .server
        .core()
        .db
        .read(|c| Ok(c.query_row("SELECT file_path FROM draft_attachments", [], |r| r.get(0))?))
        .await
        .unwrap();
    assert_eq!(std::fs::read(kept).unwrap(), b"numbers");
    assert_eq!(subjects(w.server.core()).await, ["still with a file"]);

    // A device can't name a file of the server.
    let mut forged = next_request(a).await;
    forged.ops = vec![comail_protocol::ops::Op {
        id: "11111111-1111-4111-8111-111111111111".into(),
        command: "save_draft".into(),
        args: draft(
            None,
            "thief",
            json!([{ "filePath": "/etc/passwd", "filename": "x" }]),
        ),
        at: now_ms(),
        creates: vec![],
        base: None,
    }];
    let reply = w.server.apply(forged).await.unwrap();
    assert_eq!(reply.results[0].error.as_ref().unwrap().code, "invalid");
}

#[tokio::test]
async fn an_op_cut_off_after_its_change_is_not_repeated() {
    let w = world(109, 1).await;
    let a = &w.copies[0];
    save(a, None, "once").await;
    call(a, "use_snippet", json!({ "snippetId": 1 }))
        .await
        .unwrap();
    let request = next_request(a).await;
    let first = w.server.apply(request.clone()).await.unwrap();
    // As if the server had stopped before it stored the answers.
    w.server
        .core()
        .db
        .write(|c| {
            c.execute("UPDATE sync_ops SET result = NULL", [])?;
            Ok(())
        })
        .await
        .unwrap();
    let again = w.server.apply(request).await.unwrap();
    assert_eq!(again.results.len(), first.results.len());
    assert_eq!(subjects(w.server.core()).await, ["once"]);
    assert_eq!(
        count(w.server.core(), "SELECT usage_count FROM snippets").await,
        1
    );
}

#[tokio::test]
async fn a_server_restored_from_an_old_backup_gets_the_lost_changes_again() {
    let w = world(110, 2).await;
    let server_dir = w._dir.path().join("server");
    let backup = w._dir.path().join("backup.db");
    let to = backup.to_string_lossy().into_owned();
    w.server
        .core()
        .db
        .write(move |c| Ok(c.execute("VACUUM INTO ?1", [to]).map(|_| ())?))
        .await
        .unwrap();
    // This server says what is backed up, so copies keep what isn't.
    w.lines[0].keep_all();
    let id = save(&w.copies[0], None, "after the backup").await;
    w.copies[0].sync().await.unwrap();
    save(&w.copies[0], Some(id), "after the backup, edited").await;
    w.copies[0].sync().await.unwrap();
    w.copies[1].sync().await.unwrap();
    assert_same(&w, "before the restore").await;

    let World {
        _dir,
        server,
        lines,
        copies,
    } = w;
    for line in &lines {
        line.replace_server(None);
    }
    server
        .core()
        .shutdown(std::time::Duration::from_secs(1))
        .await;
    server.core().db.close().await.unwrap();
    drop(server);
    let db = Paths::for_tests(&server_dir).db_file();
    assert!(!Path::new(&format!("{}-wal", db.display())).exists());
    std::fs::copy(&backup, &db).unwrap();
    let restored = Arc::new(SyncServer::new(
        start(&server_dir, SyncRole::Server, true).await,
        None,
    ));
    assert!(subjects(restored.core()).await.is_empty());
    for line in &lines {
        line.replace_server(Some(restored.clone()));
    }
    let w = World {
        _dir,
        server: restored,
        lines,
        copies,
    };

    for copy in [0, 1, 0, 1] {
        w.copies[copy].sync().await.unwrap();
    }
    assert_eq!(
        subjects(w.server.core()).await,
        ["after the backup, edited"]
    );
    assert_same(&w, "after the restore").await;
}

#[tokio::test]
async fn a_database_can_only_be_opened_as_what_it_is() {
    let w = world(111, 1).await;
    for (folder, role) in [
        ("copy 0", SyncRole::Standalone),
        ("copy 0", SyncRole::Server),
        ("server", SyncRole::Standalone),
        ("server", SyncRole::Replica),
    ] {
        let opened = Core::start_with(
            Paths::for_tests(&w._dir.path().join(folder)),
            CoreOptions {
                credentials: Credentials::new(NoSecrets),
                local_embeddings: false,
                mcp_server: false,
                role,
                ..Default::default()
            },
        )
        .await;
        assert!(opened.is_err(), "{folder} as {role:?}");
    }
}

/// A device with a fresh app: no accounts, some settings of its own.
async fn fresh_copy(w: &World, name: &str) -> (Replica, Arc<Line>) {
    let dir = w._dir.path().join(name);
    let core = start(&dir, SyncRole::Standalone, false).await;
    let mut settings = core.get_settings().await.unwrap();
    settings.undo_send_seconds = 77;
    core.set_settings(settings).await.unwrap();
    core.shutdown(std::time::Duration::from_secs(1)).await;
    drop(core);
    let line = Arc::new(Line {
        server: Mutex::new(Some(w.server.clone())),
        state: Mutex::new(LineState {
            rng: StdRng::seed_from_u64(1),
            lost: 0,
            old: Vec::new(),
            keep_all: false,
            answers: false,
            server_id: "home".into(),
        }),
    });
    let core = start(&dir, SyncRole::Replica, false).await;
    (Replica::new(core, line.clone(), None), line)
}

#[tokio::test]
async fn pictures_inside_a_message_come_from_the_server() {
    let w = world(121, 1).await;
    let home = w.server.core();
    home.db
        .write(|c| {
            c.execute_batch(
                r#"INSERT INTO attachments (id, message_id, part_id, filename, mime_type, size,
                                           content_id, is_inline)
                       VALUES (900, 3, 1, 'image.png', 'image/png', 7, 'pic@test.dev', 1);
                   UPDATE message_bodies SET html_body = '<p>Look</p><img src="cid:pic@test.dev">'
                       WHERE message_id = 3;"#,
            )?;
            Ok(())
        })
        .await
        .unwrap();
    home.store_attachment(900, b"picture").await.unwrap();
    let (copy, _line) = fresh_copy(&w, "reader").await;
    let copy = Arc::new(copy);
    copy.lend_files().await;
    copy.sync().await.unwrap();

    // The message opens at once, and the picture follows.
    let html = async || {
        let thread = copy.core().get_thread(3).await.unwrap();
        thread.messages[0].html_body.clone().unwrap()
    };
    assert!(html().await.contains("cid:pic@test.dev"));
    for _ in 0..200 {
        if html().await.contains("data:image/png;base64,cGljdHVyZQ==") {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("the picture never came");
}

#[tokio::test]
async fn a_reinstalled_app_gets_everything_back() {
    let mut w = world(120, 2).await;
    let (lost, other) = (w.copies.remove(0), 0);
    let id = save(&lost, None, "accepted").await;
    send(&lost, id, now_ms() + DAY).await.unwrap();
    lost.sync().await.unwrap();
    save(&lost, None, "never uploaded").await;
    save(&w.copies[other], None, "of the other device").await;
    // The phone is gone, and with it what it had not handed over.
    drop(lost);
    w.lines.remove(0);

    let (again, line) = fresh_copy(&w, "reinstalled").await;
    again.sync().await.unwrap();
    assert_eq!(
        count(again.core(), "SELECT COUNT(*) FROM accounts").await,
        1
    );
    // Its local ids start over, and so meet those the lost device once used.
    let id = save(&again, None, "after reinstalling").await;
    assert_eq!(id, -2);
    save(&again, Some(id), "after reinstalling, edited").await;
    again.sync().await.unwrap();
    w.copies[other].sync().await.unwrap();
    again.sync().await.unwrap();
    w.copies.push(again);
    w.lines.push(line);

    assert_eq!(count(w.server.core(), SENDS).await, 1);
    assert_eq!(
        subjects(w.server.core()).await,
        [
            "accepted",
            "after reinstalling, edited",
            "of the other device"
        ]
    );
    assert_same(&w, "after the reinstall").await;
}

#[tokio::test]
async fn another_server_at_the_address_gets_nothing() {
    let w = world(121, 1).await;
    let (a, line) = (&w.copies[0], &w.lines[0]);
    save(a, None, "unsent").await;
    // Any failure makes the copy ask again who is there.
    line.set_lost(100);
    a.sync().await.unwrap_err();
    line.set_lost(0);
    line.state.lock().unwrap().server_id = "stranger".into();
    for _ in 0..2 {
        let error = a.sync().await.unwrap_err();
        assert!(matches!(
            error,
            SyncError::Transport(TransportError::OtherServer)
        ));
        assert!(error.needs_person());
    }
    let refused = call(a, "save_snippet", json!({})).await.unwrap_err();
    assert!(refused.contains("other_server"), "{refused}");
    assert!(subjects(w.server.core()).await.is_empty());
    assert_eq!(subjects(a.core()).await, ["unsent"]);

    // The right one is back, wherever it is now.
    line.state.lock().unwrap().server_id = "home".into();
    a.sync().await.unwrap();
    assert_eq!(subjects(w.server.core()).await, ["unsent"]);
    assert_same(&w, "after the right server came back").await;
}

fn shown(subject: &str, state: &str, from: &str) -> (String, String, String) {
    (subject.into(), state.into(), from.into())
}

/// The Outbox as the screen gets it: subject, state, and who sends it.
async fn outbox(core: &Core) -> Vec<(String, String, String)> {
    let list = json!({ "view": "outbox" });
    let page = comail_api::dispatch(core, "list_threads", &list, Box::new(|_| {})).await;
    let page: Value = serde_json::from_str(&page.unwrap()).unwrap();
    let mut rows = Vec::new();
    for thread in page["threads"].as_array().unwrap() {
        let open = json!({ "threadId": thread["id"] });
        let detail = comail_api::dispatch(core, "get_thread", &open, Box::new(|_| {})).await;
        let detail: Value = serde_json::from_str(&detail.unwrap()).unwrap();
        let message = &detail["messages"][0];
        assert_eq!(message["sendFrom"], thread["sendFrom"]);
        assert_eq!(message["sendState"], thread["sendState"]);
        // A date to show for everything that is still to go out.
        assert_eq!(message["sendAt"].is_i64(), message["sendFrom"].is_string());
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        rows.push((
            text(&message["subject"]),
            text(&message["sendState"]),
            text(&message["sendFrom"]),
        ));
    }
    rows.sort();
    rows
}

#[tokio::test]
async fn leaving_the_server_keeps_everything_and_sends_nothing() {
    let w = world(130, 1).await;
    let a = &w.copies[0];
    let there = save(a, None, "the server sends this").await;
    send(a, there, now_ms() + DAY).await.unwrap();
    a.sync().await.unwrap();
    let unsure = save(a, None, "perhaps").await;
    send(a, unsure, now_ms() + DAY).await.unwrap();
    let asked = next_request(a).await;
    assert_eq!(asked.ops.len(), 2);
    let waiting = save(a, None, "never left").await;
    send(a, waiting, now_ms() - 1).await.unwrap();
    save(a, None, "just a draft").await;
    let star = json!({ "args": { "kind": "star", "threadIds": [3] } });
    call(a, "perform_action", star).await.unwrap();
    let before = subjects(a.core()).await;

    assert_eq!(
        outbox(a.core()).await,
        [
            shown("never left", "queued", "waiting"),
            shown("perhaps", "queued", "waiting"),
            shown("the server sends this", "queued", "server"),
        ]
    );

    let left = a.core().db.write(copy::detach).await.unwrap();
    // What the person sees: nothing is missing, and only a message the server
    // can't have is an ordinary failure, which offers to send it again.
    assert_eq!(
        outbox(a.core()).await,
        [
            shown("never left", "not_sent", ""),
            shown("perhaps", "may_still_send", ""),
            shown("the server sends this", "unconfirmed", "server"),
        ]
    );
    assert_eq!(subjects(a.core()).await, before);
    assert_eq!(
        (left.not_sent.len(), left.unsure.len(), left.at_server.len()),
        (1, 1, 1)
    );
    // Nothing goes out from here, not even what is overdue.
    assert_eq!(count(a.core(), SENDS).await, 0);
    let mut reasons: Vec<(String, String)> = a
        .core()
        .db
        .read(|c| {
            Ok(c.prepare(
                "SELECT m.subject, a.last_error FROM pending_actions a
                 JOIN messages m ON m.id = a.message_id WHERE a.kind = 'send'",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
        })
        .await
        .unwrap();
    reasons.sort();
    let expected = [
        ("never left", "This message was not sent."),
        ("perhaps", "Your server may still send this message."),
        (
            "the server sends this",
            "Your server has this message and sends it.",
        ),
    ];
    assert_eq!(reasons, expected.map(|(a, b)| (a.to_owned(), b.to_owned())));
    for table in ["messages", "threads", "pending_actions"] {
        let sql: &'static str = match table {
            "messages" => "SELECT COUNT(*) FROM messages WHERE id < 0",
            "threads" => "SELECT COUNT(*) FROM threads WHERE id < 0",
            _ => "SELECT COUNT(*) FROM pending_actions WHERE id < 0",
        };
        assert_eq!(count(a.core(), sql).await, 0, "{table}");
    }
    assert_eq!(
        count(a.core(), "SELECT COUNT(*) FROM pragma_foreign_key_check").await,
        0
    );

    // It opens as an ordinary mailbox, and the unsent message can be edited.
    let dir = w._dir.path().join("copy 0");
    a.core().shutdown(std::time::Duration::from_secs(1)).await;
    let core = start(&dir, SyncRole::Standalone, false).await;
    let id = left.not_sent[0];
    let edit = draft(Some(id), "never left, edited", json!([]));
    comail_api::dispatch(&core, "save_draft", &edit, Box::new(|_| {}))
        .await
        .unwrap();
    let new = draft(None, "made afterwards", json!([]));
    let reply = comail_api::dispatch(&core, "save_draft", &new, Box::new(|_| {})).await;
    assert!(!reply.unwrap().contains('-'), "ids are ordinary again");
}

#[tokio::test]
async fn changes_are_kept_until_a_backup_has_them() {
    let w = world(131, 1).await;
    let dir = w._dir.path().join("careful");
    seed(&dir).await;
    let careful = Arc::new(SyncServer::new(
        start(&dir, SyncRole::Server, false).await,
        Some(0),
    ));
    let line = Arc::new(Line {
        server: Mutex::new(Some(careful.clone())),
        state: Mutex::new(LineState {
            rng: StdRng::seed_from_u64(1),
            lost: 0,
            old: Vec::new(),
            keep_all: false,
            answers: false,
            server_id: "careful".into(),
        }),
    });
    let core = start(&w._dir.path().join("kept"), SyncRole::Replica, false).await;
    let a = Replica::new(core, line, None);
    a.sync().await.unwrap();
    save(&a, None, "precious").await;
    a.sync().await.unwrap();
    const KEPT: &str = "SELECT COUNT(*) FROM sync_outbox";
    assert_eq!(count(a.core(), KEPT).await, 1);
    assert_eq!(a.core().db.read(|c| copy::waiting(c)).await.unwrap(), 0);
    let seq = careful.current_seq().await.unwrap();
    careful.set_backed_up(seq);
    a.sync().await.unwrap();
    assert_eq!(count(a.core(), KEPT).await, 0);
}

#[tokio::test]
async fn uploaded_files_go_when_nothing_uses_them() {
    let w = world(132, 0).await;
    use sha2::Digest;
    let server = &w.server;
    let core = server.core();
    let id = |bytes: &[u8]| BlobId::from_digest(&sha2::Sha256::digest(bytes).into());
    let (used, unused) = (id(b"used"), id(b"unused"));
    assert!(core.store_blob(&used, b"used").await.unwrap());
    let upload = w._dir.path().join("upload");
    std::fs::write(&upload, b"unused").unwrap();
    assert!(!core.store_blob_file(&used, &upload).await.unwrap());
    assert!(core.store_blob_file(&unused, &upload).await.unwrap());
    assert_eq!(core.blob_size(&unused).await, Some(6));
    let file = json!({ "filePath": core.blob_path(&used), "filename": "a.txt" });
    let args = draft(None, "with a file", json!([file]));
    comail_api::dispatch(core, "save_draft", &args, Box::new(|_| {}))
        .await
        .unwrap();
    assert_eq!(server.prune_blobs(now_ms() - DAY).await.unwrap(), 0);
    assert_eq!(server.prune_blobs(now_ms() + 1).await.unwrap(), 1);
    assert_eq!(core.blob_size(&unused).await, None);
    assert!(core.has_blob(&used).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_choice_to_track_reaches_the_server_and_opens_reach_every_copy() {
    let w = world(31, 2).await;
    let status =
        async |copy: &Replica| call(copy, "open_tracking_status", json!({})).await.unwrap();
    assert_eq!(status(&w.copies[0]).await["reason"], "no_address");
    // What a server started with an address has.
    let core = w.server.core();
    core.db
        .write(|c| {
            Ok(c.execute(
                "INSERT INTO open_addresses (base, current) VALUES ('https://open.test', 1)",
                [],
            )?)
        })
        .await
        .unwrap();
    settle(&w).await;
    assert_eq!(
        status(&w.copies[1]).await,
        json!({ "available": true, "address": "https://open.test", "reason": null })
    );

    let mut args = draft(None, "tracked", json!([]));
    args["args"]["trackOpens"] = json!(true);
    let id = call(&w.copies[0], "save_draft", args).await.unwrap()["draftId"].clone();
    settle(&w).await;
    let chosen = "SELECT COUNT(*) FROM drafts_meta WHERE track_opens = 1";
    for core in [core, w.copies[0].core(), w.copies[1].core()] {
        assert_eq!(count(core, chosen).await, 1);
    }
    let (server_id, shared): (i64, String) = core
        .db
        .read(|c| {
            let id = c.query_row("SELECT message_id FROM drafts_meta", [], |r| r.get(0))?;
            Ok((id, feed::draft_digest(c, id)?.unwrap()))
        })
        .await
        .unwrap();
    assert!(id.as_i64().is_some());
    // An app that doesn't know of the choice leaves it alone.
    call(
        &w.copies[1],
        "save_draft",
        draft(Some(server_id), "edited", json!([])),
    )
    .await
    .unwrap();
    settle(&w).await;
    assert_eq!(count(core, chosen).await, 1);
    // Another choice is another version of the draft.
    let digest = async || {
        core.db
            .read(move |c| Ok(feed::draft_digest(c, server_id)?.unwrap()))
            .await
            .unwrap()
    };
    let before = digest().await;
    assert_ne!(before, shared);
    let mut args = draft(Some(server_id), "edited", json!([]));
    args["args"]["trackOpens"] = json!(null);
    call(&w.copies[1], "save_draft", args).await.unwrap();
    settle(&w).await;
    assert_eq!(count(core, chosen).await, 0);
    assert_ne!(digest().await, before);

    // Sent, with its image, and then opened.
    core.db
        .write(|c| {
            Ok(c.execute_batch(
                "UPDATE messages SET is_outgoing = 1 WHERE id = 3;
                 INSERT INTO open_tokens (message_id, token) VALUES (3, 'abcdefabcdefabcdefabcdefabcdefab');
                 INSERT INTO message_opens (message_id) VALUES (3);",
            )?)
        })
        .await
        .unwrap();
    settle(&w).await;
    let opens = async |copy: &Replica| {
        let thread = call(copy, "get_thread", json!({ "threadId": 3 })).await;
        thread.unwrap()["messages"][0]["opens"].clone()
    };
    assert_eq!(
        opens(&w.copies[0]).await,
        json!({ "first": null, "last": null, "count": 0 })
    );
    core.record_open("abcdefabcdefabcdefabcdefabcdefab", 5_000)
        .await
        .unwrap();
    settle(&w).await;
    for copy in &w.copies {
        assert_eq!(
            opens(copy).await,
            json!({ "first": 5_000, "last": 5_000, "count": 1 })
        );
        // The image's name stays with the server.
        assert_eq!(
            count(copy.core(), "SELECT COUNT(*) FROM open_tokens").await,
            0
        );
    }
    assert_same(&w, "after an open").await;
}

/// An AI app on a computer that uses a server: it reads the copy, and what it
/// changes reaches the server like a change made in the interface.
#[tokio::test]
async fn ai_apps_change_the_server_through_the_copy() {
    let mut world = world(77, 1).await;
    let first = world.copies.remove(0);
    first
        .core()
        .shutdown(std::time::Duration::from_secs(1))
        .await;
    drop(first);
    let core = Core::start_with(
        Paths::for_tests(&world._dir.path().join("copy 0")),
        CoreOptions {
            credentials: Credentials::new(NoSecrets),
            local_embeddings: false,
            role: SyncRole::Replica,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let line = world.lines[0].clone();
    line.state.lock().unwrap().answers = true;
    let copy = Arc::new(Replica::new(core.clone(), line.clone(), None));

    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut settings = core.get_settings().await.unwrap();
    settings.mcp_enabled = true;
    settings.mcp_port = port;
    settings.mcp_allow_drafts = true;
    settings.mcp_allow_actions = true;
    settings.mcp_allow_send = false;
    settings.mcp_allow_settings = true;
    core.set_settings(settings).await.unwrap();

    // Until changes can be passed on nothing listens, and nothing is changed.
    assert!(!core.mcp_status().await.unwrap().running);
    let archive = json!({ "action": "archive", "thread_ids": [3] });
    assert!(
        core.mcp_tool("modify_threads", archive.clone())
            .await
            .is_err()
    );
    copy.lend_commands().await.unwrap();
    let status = core.mcp_status().await.unwrap();
    assert!(status.running, "{:?}", status.error);
    std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();

    let tool = async |name: &str, args: Value| -> Value {
        serde_json::from_str(&core.mcp_tool(name, args).await.unwrap()).unwrap()
    };
    // A draft and an archived conversation wait here, and go to the server.
    let new = json!({ "to": ["a@test.dev"], "subject": "By an AI app", "body": "Hello" });
    let id = tool("create_draft", new).await["draft_id"]
        .as_i64()
        .unwrap();
    assert!(id < 0, "made on the copy, not known to the server yet");
    tool("modify_threads", archive).await;
    copy.sync().await.unwrap();
    let server = world.server.core();
    assert!(subjects(server).await.contains(&"By an AI app".to_string()));
    const ARCHIVED: &str = "SELECT COUNT(*) FROM messages WHERE thread_id = 3 AND folder_id = 2";
    assert_eq!(count(server, ARCHIVED).await, 1);

    // The app still has the id from before the server knew the draft.
    tool(
        "update_draft",
        json!({ "draft_id": id, "subject": "Changed later" }),
    )
    .await;
    copy.sync().await.unwrap();
    assert!(
        subjects(server)
            .await
            .contains(&"Changed later".to_string())
    );

    // What only the server can do happens there, and comes back.
    let saved = tool("save_snippet", json!({ "name": "bye", "body": "Goodbye" })).await;
    assert_eq!(saved["name"], "bye");
    assert_eq!(
        count(server, "SELECT COUNT(*) FROM snippets WHERE name = 'bye'").await,
        1
    );
    let found = tool("search_emails", json!({ "query": "Topic 5" })).await;
    assert_eq!(found["threads"][0]["thread_id"], 5);

    // A body the copy doesn't have is asked for, and not marked as coming.
    core.db
        .write(|c| {
            Ok(c.execute_batch(
                "DELETE FROM message_bodies WHERE message_id = 6;
                 UPDATE messages SET body_state = 'none' WHERE id = 6;",
            )?)
        })
        .await
        .unwrap();
    let read = tool("get_thread", json!({ "thread_id": 6 })).await;
    assert_eq!(read["messages"][0]["body"], "body 6");
    assert_eq!(read["messages"][0]["body_pending"], false);

    // The permissions are this computer's.
    let refused = core.mcp_tool("send_draft", json!({ "draft_id": id })).await;
    assert!(refused.is_err());

    // Without a server, changes wait and the rest says why it can't be done.
    {
        let mut line = line.state.lock().unwrap();
        line.answers = false;
        line.lost = 100;
    }
    tool(
        "modify_threads",
        json!({ "action": "archive", "thread_ids": [4] }),
    )
    .await;
    let failed = core
        .mcp_tool("save_snippet", json!({ "name": "x", "body": "y" }))
        .await;
    assert!(!failed.unwrap_err().starts_with('{'));
    core.shutdown(std::time::Duration::from_secs(1)).await;
}
