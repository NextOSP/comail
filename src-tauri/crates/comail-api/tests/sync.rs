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
    device: String,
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
        feed::page(&self.server().core().db, request)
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
            self.server()
                .apply(&self.device, old.ops)
                .await
                .map_err(internal)?;
        }
        let mut reply = self
            .server()
            .apply(&self.device, request.ops)
            .await
            .map_err(internal)?;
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

    async fn attachment(&self, _: i64) -> std::result::Result<Vec<u8>, TransportError> {
        Err(TransportError::Unreachable)
    }

    async fn rpc(
        &self,
        _: &str,
        _: &Value,
        _: OpenUrl,
    ) -> std::result::Result<std::result::Result<String, String>, TransportError> {
        Err(TransportError::Unreachable)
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
    let server = Arc::new(SyncServer::new(core));
    let mut world = World {
        server: server.clone(),
        lines: Vec::new(),
        copies: Vec::new(),
        _dir: dir,
    };
    for n in 0..copies {
        let line = Arc::new(Line {
            server: Mutex::new(Some(server.clone())),
            device: format!("device {n}"),
            state: Mutex::new(LineState {
                rng: StdRng::seed_from_u64(seed_value * 10 + n as u64),
                lost: 0,
                old: Vec::new(),
                keep_all: false,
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
    let ops = a.core().db.write(|c| copy::take(c, 100)).await.unwrap();
    assert_eq!(ops.len(), 3);
    let first = w.server.apply("device 0", ops.clone()).await.unwrap();
    for _ in 0..3 {
        assert_eq!(
            w.server.apply("device 0", ops.clone()).await.unwrap(),
            first
        );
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
    let mut other = ops[0].clone();
    other.args["args"]["subject"] = "another".into();
    let reply = w.server.apply("device 0", vec![other]).await.unwrap();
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
    let ops = a.core().db.write(|c| copy::take(c, 100)).await.unwrap();
    let commands: Vec<_> = ops.iter().map(|o| o.command.as_str()).collect();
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
    let ops = a.core().db.write(|c| copy::take(c, 100)).await.unwrap();
    let reply = w.server.apply("device 0", ops).await.unwrap();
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
    let ops = vec![comail_protocol::ops::Op {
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
    let reply = w.server.apply("device 0", ops).await.unwrap();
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
    let ops = a.core().db.write(|c| copy::take(c, 100)).await.unwrap();
    let first = w.server.apply("device 0", ops.clone()).await.unwrap();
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
    let again = w.server.apply("device 0", ops).await.unwrap();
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
    drop(server);
    // The last connection takes the log files with it.
    let db = Paths::for_tests(&server_dir).db_file();
    let log = format!("{}-wal", db.display());
    while Path::new(&log).exists() {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    std::fs::copy(&backup, &db).unwrap();
    let restored = Arc::new(SyncServer::new(
        start(&server_dir, SyncRole::Server, true).await,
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
