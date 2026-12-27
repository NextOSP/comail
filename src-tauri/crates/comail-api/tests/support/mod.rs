//! A computer with its own mail, and a server beside it that can be told to
//! fail.
#![allow(dead_code)]

use async_trait::async_trait;
use comail_api::OpenUrl;
use comail_api::moving::MoveTransport;
use comail_api::replica::{Transport, TransportError};
use comail_api::server::SyncServer;
use comail_core::accounts::credentials::{CredentialStore, Credentials};
use comail_core::config::Paths;
use comail_core::error::Result;
use comail_core::models::now_ms;
use comail_core::moving::server::MoveError;
use comail_core::replication::feed;
use comail_core::{Core, CoreOptions, SyncRole};
use comail_protocol::blob::BlobId;
use comail_protocol::error::{ApiError, ErrorCode};
use comail_protocol::info::ServerInfo;
use comail_protocol::moving::{MoveBegin, MoveBundle, MoveCommit, MoveSecrets, MoveStatus};
use comail_protocol::ops::{OpsReply, OpsRequest};
use comail_protocol::sync::SyncPage;
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const DAY: i64 = 86_400_000;

/// A keychain in memory.
#[derive(Clone, Default)]
pub struct Keychain(pub Arc<Mutex<BTreeMap<String, String>>>);

impl Keychain {
    pub fn names(&self) -> Vec<String> {
        self.0.lock().unwrap().keys().cloned().collect()
    }

    pub fn holds(&self, secret: &str) -> bool {
        self.0.lock().unwrap().values().any(|s| s == secret)
    }
}

impl CredentialStore for Keychain {
    fn store(&self, key: &str, secret: &str) -> Result<()> {
        self.0.lock().unwrap().insert(key.into(), secret.into());
        Ok(())
    }
    fn load(&self, key: &str) -> Result<Option<String>> {
        Ok(self.0.lock().unwrap().get(key).cloned())
    }
    fn delete(&self, key: &str) -> Result<()> {
        self.0.lock().unwrap().remove(key);
        Ok(())
    }
}

pub fn options(keychain: &Keychain, role: SyncRole) -> CoreOptions {
    CoreOptions {
        credentials: Credentials::new(keychain.clone()),
        local_embeddings: false,
        mcp_server: false,
        role,
        ..Default::default()
    }
}

pub async fn start(dir: &Path, keychain: &Keychain, role: SyncRole) -> Core {
    Core::start_with(Paths::for_tests(dir), options(keychain, role))
        .await
        .unwrap()
}

pub async fn stop(core: Core) {
    core.shutdown(Duration::from_secs(5)).await;
    core.db.close().await.unwrap();
}

pub async fn call(core: &Core, command: &str, args: Value) -> Value {
    let reply = comail_api::dispatch(core, command, &args, Box::new(|_| {})).await;
    serde_json::from_str(&reply.unwrap()).unwrap()
}

pub fn draft(subject: &str, files: Value) -> Value {
    json!({ "args": {
        "draftId": null, "accountId": 1, "to": [{ "email": "to@test.dev" }], "cc": [], "bcc": [],
        "subject": subject, "bodyText": subject, "mode": "new", "attachments": files,
    }})
}

/// One account, a snippet, a plain draft with a file and a scheduled message.
/// The account's server is a closed port, so nothing ever really goes out.
pub async fn computer(dir: &Path, keychain: &Keychain) -> Core {
    let core = start(dir, keychain, SyncRole::Standalone).await;
    core.db
        .write(|c| {
            Ok(c.execute_batch(
                "INSERT INTO accounts (id, email, display_name, provider, auth_kind, username,
                                       imap_host, imap_port, smtp_host, smtp_port, created_at)
                 VALUES (1, 'me@test.dev', 'Me', 'imap', 'password', 'me@test.dev', '127.0.0.1', 1,
                         '127.0.0.1', 1, 0);
                 INSERT INTO folders (id, account_id, imap_name, role) VALUES
                     (1, 1, 'INBOX', 'inbox'), (4, 1, 'Drafts', 'drafts'), (5, 1, 'Sent', 'sent');
                 INSERT INTO snippets (id, name, body_text) VALUES (1, 'hi', 'Hello');",
            )?)
        })
        .await
        .unwrap();
    keychain
        .0
        .lock()
        .unwrap()
        .insert("1:password".into(), "mail password".into());
    let file = dir.join("notes.txt");
    std::fs::write(&file, "the notes").unwrap();
    let files = json!([{ "filePath": file, "filename": "notes.txt" }]);
    call(&core, "save_draft", draft("with a file", files)).await;
    schedule(&core, "scheduled").await;
    core
}

pub async fn schedule(core: &Core, subject: &str) -> i64 {
    let saved = call(core, "save_draft", draft(subject, json!([]))).await;
    let args = json!({ "draftId": saved["draftId"], "sendAt": now_ms() + DAY });
    call(core, "queue_send", json!({ "args": args })).await;
    saved["draftId"].as_i64().unwrap()
}

/// The messages this side would send when their time comes.
pub async fn will_send(core: &Core) -> Vec<String> {
    core.db
        .read(|c| {
            Ok(c.prepare(
                "SELECT m.subject FROM pending_actions a JOIN messages m ON m.id = a.message_id
                 WHERE a.kind = 'send' AND a.state = 'pending'
                   AND NOT EXISTS (SELECT 1 FROM app_settings p, json_each(p.value) j
                                   WHERE p.key = 'sending_paused'
                                     AND (j.value = 'all' OR j.value = m.id))
                 ORDER BY 1",
            )?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
        })
        .await
        .unwrap()
}

pub async fn subjects(core: &Core) -> Vec<String> {
    core.db
        .read(|c| {
            Ok(
                c.prepare("SELECT subject FROM messages WHERE is_draft = 1 ORDER BY 1")?
                    .query_map([], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?,
            )
        })
        .await
        .unwrap()
}

pub async fn number(core: &Core, sql: &'static str) -> i64 {
    core.db
        .read(move |c| Ok(c.query_row(sql, [], |r| r.get(0))?))
        .await
        .unwrap()
}

#[derive(Debug, Clone, PartialEq)]
pub enum Fault {
    /// The request doesn't arrive.
    Lost,
    /// It does, and the answer is lost.
    AnswerLost,
    Refused(ErrorCode),
}

/// A server in the same process.
pub struct Near {
    pub sync: SyncServer,
    pub id: String,
    /// What goes wrong next, by the step's name.
    pub faults: Mutex<VecDeque<(&'static str, Fault)>>,
    /// The steps that arrived.
    pub seen: Mutex<Vec<&'static str>>,
    turn: tokio::sync::Mutex<()>,
}

impl Near {
    pub async fn new(dir: &Path, keychain: &Keychain) -> Arc<Self> {
        let core = start(dir, keychain, SyncRole::Server).await;
        Arc::new(Near {
            sync: SyncServer::new(core, None),
            id: "home".into(),
            faults: Default::default(),
            seen: Default::default(),
            turn: Default::default(),
        })
    }

    pub fn core(&self) -> &Core {
        self.sync.core()
    }

    pub fn fail(&self, step: &'static str, fault: Fault) {
        self.faults.lock().unwrap().push_back((step, fault));
    }

    async fn step<T>(
        &self,
        name: &'static str,
        work: impl Future<Output = std::result::Result<T, TransportError>>,
    ) -> std::result::Result<T, TransportError> {
        let fault = {
            let mut faults = self.faults.lock().unwrap();
            let at = faults.iter().position(|(step, _)| *step == name);
            at.and_then(|at| faults.remove(at)).map(|(_, fault)| fault)
        };
        match fault {
            Some(Fault::Lost) => return Err(TransportError::Unreachable),
            Some(Fault::Refused(code)) => {
                return Err(TransportError::Refused(ApiError::new(code, "as told")));
            }
            _ => {}
        }
        let _turn = self.turn.lock().await;
        self.seen.lock().unwrap().push(name);
        let answer = work.await;
        match fault {
            None => answer,
            Some(_) => Err(TransportError::Unreachable),
        }
    }
}

type Answer = std::result::Result<MoveStatus, TransportError>;

pub fn answer(result: std::result::Result<MoveStatus, MoveError>) -> Answer {
    result.map_err(|e| match e {
        MoveError::Refused(e) => TransportError::Refused(e),
        MoveError::Failed(e) => panic!("the server failed: {e}"),
    })
}

#[async_trait]
impl MoveTransport for Near {
    async fn begin(&self, begin: &MoveBegin) -> Answer {
        let work = async { answer(self.core().move_begin(begin.clone()).await) };
        self.step("begin", work).await
    }

    async fn status(&self, id: &str) -> Answer {
        let work = async { answer(self.core().move_status(id).await) };
        self.step("status", work).await
    }

    async fn bundle(&self, id: &str, bundle: &MoveBundle) -> Answer {
        let text = serde_json::to_string(bundle).unwrap();
        assert!(!text.contains("mail password"), "a secret in the bundle");
        let bundle = serde_json::from_str(&text).unwrap();
        let work = async { answer(self.core().move_bundle(id, bundle).await) };
        self.step("bundle", work).await
    }

    async fn secrets(&self, id: &str, secrets: &MoveSecrets) -> Answer {
        let work = async { answer(self.core().move_secrets(id, secrets.clone()).await) };
        self.step("secrets", work).await
    }

    async fn commit(&self, id: &str, commit: &MoveCommit) -> Answer {
        let work = async { answer(self.core().move_commit(id, commit.clone()).await) };
        self.step("commit", work).await
    }

    async fn cancel(&self, id: &str) -> Answer {
        let work = async { answer(self.core().move_cancel(id).await) };
        self.step("cancel", work).await
    }

    async fn abandon(&self, id: &str) -> Answer {
        let work = async { answer(self.core().move_abandon(id).await) };
        self.step("abandon", work).await
    }

    async fn put_file(
        &self,
        id: &BlobId,
        bytes: Vec<u8>,
    ) -> std::result::Result<(), TransportError> {
        let work = self.put_blob(id, bytes);
        self.step("put_file", work).await
    }
}

#[async_trait]
impl Transport for Near {
    async fn info(&self) -> std::result::Result<ServerInfo, TransportError> {
        Ok(info(&self.id, false))
    }

    async fn sync(
        &self,
        epoch: Option<&str>,
        cursor: Option<i64>,
        body_days: Option<i64>,
    ) -> std::result::Result<SyncPage, TransportError> {
        let request = feed::PageRequest {
            epoch: epoch.map(Into::into),
            cursor,
            limit: None,
            body_days,
        };
        let work = async {
            self.sync
                .page(request)
                .await
                .unwrap()
                .ok_or_else(|| TransportError::Refused(ApiError::new(ErrorCode::Reset, "")))
        };
        self.step("sync", work).await
    }

    async fn ops(&self, request: &OpsRequest) -> std::result::Result<OpsReply, TransportError> {
        let work = async { Ok(self.sync.apply(request.clone()).await.unwrap()) };
        self.step("ops", work).await
    }

    async fn put_blob(
        &self,
        id: &BlobId,
        bytes: Vec<u8>,
    ) -> std::result::Result<(), TransportError> {
        assert!(self.core().store_blob(id, &bytes).await.unwrap());
        Ok(())
    }

    async fn get_blob(&self, id: &BlobId) -> std::result::Result<Vec<u8>, TransportError> {
        Ok(self.core().blob_bytes(id).await.unwrap())
    }

    async fn attachment(&self, _: i64) -> std::result::Result<Vec<u8>, TransportError> {
        Err(TransportError::Unreachable)
    }

    async fn rpc(
        &self,
        command: &str,
        args: &Value,
        open_url: OpenUrl,
    ) -> std::result::Result<std::result::Result<String, String>, TransportError> {
        Ok(comail_api::dispatch(self.core(), command, args, open_url).await)
    }
}

pub fn info(id: &str, needs_setup: bool) -> ServerInfo {
    ServerInfo {
        server_id: id.into(),
        protocol_min: 1,
        protocol_max: 1,
        version: "test".into(),
        needs_setup,
        now: now_ms(),
    }
}
