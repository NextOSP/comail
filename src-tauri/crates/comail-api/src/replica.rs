//! A copy of a server's mailbox on this device: commands work at once and
//! offline, and what they change is handed to the server when it can be
//! reached.

use crate::{OpenUrl, Policy, dispatch, policy};
use async_trait::async_trait;
use comail_core::Core;
use comail_core::error::{CoreError, Result};
use comail_core::events::CoreEvent;
use comail_core::models::now_ms;
use comail_core::replication::schema::DEVICE_SETTINGS;
use comail_core::replication::{self, copy, map_ids};
use comail_protocol::blob::{BlobFile, BlobId};
use comail_protocol::error::{ApiError, ErrorCode};
use comail_protocol::info::ServerInfo;
use comail_protocol::ops::{IdKind, Op, OpStatus, OpsReply, OpsRequest, PATCH_SETTINGS, UndoArgs};
use comail_protocol::sync::SyncPage;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Ops per request. Few, so a lost reply repeats little work.
const OPS_PER_REQUEST: usize = 25;
/// Pull this often even when the server announces nothing.
const PULL_EVERY: Duration = Duration::from_secs(180);
const RETRY_FIRST: Duration = Duration::from_secs(2);
const RETRY_MOST: Duration = Duration::from_secs(120);

/// Why a request had no answer.
#[derive(Debug, Clone, PartialEq)]
pub enum TransportError {
    /// No connection, or it broke. The server may have received the request.
    Unreachable,
    /// The server shows another certificate than the one the person confirmed.
    /// Nothing was sent.
    CertificateChanged,
    /// No public authority vouches for the server's certificate, and there was
    /// no fingerprint to compare it with. Nothing was sent.
    UntrustedCertificate,
    /// Another server answers at this address. Nothing was sent.
    OtherServer,
    /// The server refused.
    Refused(ApiError),
}

impl TransportError {
    /// What the interface is told.
    pub fn to_ipc_json(&self) -> String {
        let (code, message) = match self {
            TransportError::Unreachable => ("offline".into(), "the server can't be reached".into()),
            TransportError::CertificateChanged => (
                "certificate_changed".into(),
                "the server's certificate changed".into(),
            ),
            TransportError::UntrustedCertificate => (
                "untrusted_certificate".into(),
                "the server's certificate is not trusted".into(),
            ),
            TransportError::OtherServer => (
                "other_server".into(),
                "another server answers at this address".into(),
            ),
            TransportError::Refused(e) => (
                serde_json::to_value(e.code).unwrap_or(Value::Null),
                e.message.clone(),
            ),
        };
        json!({ "code": code, "message": message }).to_string()
    }
}

/// How a copy reaches its server. A trait, so tests need no network.
#[async_trait]
pub trait Transport: Send + Sync {
    /// `GET /v1/info`, without the token.
    async fn info(&self) -> std::result::Result<ServerInfo, TransportError>;
    /// `GET /v1/sync`. [`ErrorCode::Reset`] when the position can't be continued.
    async fn sync(
        &self,
        epoch: Option<&str>,
        cursor: Option<i64>,
        body_days: Option<i64>,
    ) -> std::result::Result<SyncPage, TransportError>;
    async fn ops(&self, request: &OpsRequest) -> std::result::Result<OpsReply, TransportError>;
    async fn put_blob(
        &self,
        id: &BlobId,
        bytes: Vec<u8>,
    ) -> std::result::Result<(), TransportError>;
    async fn get_blob(&self, id: &BlobId) -> std::result::Result<Vec<u8>, TransportError>;
    async fn attachment(&self, id: i64) -> std::result::Result<Vec<u8>, TransportError>;
    /// `POST /v1/rpc/{command}`. A command's own error is the inner one, as the
    /// JSON the interface knows.
    async fn rpc(
        &self,
        command: &str,
        args: &Value,
        open_url: OpenUrl,
    ) -> std::result::Result<std::result::Result<String, String>, TransportError>;
}

/// A change the server refused. `op` still holds what the person wrote.
#[derive(Debug, Clone)]
pub struct Refused {
    pub op: Op,
    pub code: String,
    /// The text went into a new draft.
    pub kept: bool,
}

#[derive(Debug, Default)]
pub struct Outcome {
    pub refused: Vec<Refused>,
    /// `(draft, copy)`: this device's edit was saved as a copy.
    pub copies: Vec<(i64, i64)>,
}

pub struct Replica {
    core: Core,
    transport: Arc<dyn Transport>,
    body_days: Option<i64>,
    /// One local change at a time: each is its own op.
    changing: tokio::sync::Mutex<()>,
    /// One exchange with the server at a time.
    syncing: tokio::sync::Mutex<()>,
    wake: tokio::sync::Notify,
    /// The server at the other end is the right one. False after every failure.
    checked: AtomicBool,
    open: Mutex<OpenDrafts>,
}

/// What open composers work from.
#[derive(Default)]
struct OpenDrafts {
    /// The version each draft had when it was opened.
    base: HashMap<i64, String>,
    /// Drafts whose edits continue in a copy.
    moved: HashMap<i64, i64>,
}

type Reply = std::result::Result<String, String>;

fn ipc(e: CoreError) -> String {
    e.to_ipc_json()
}

fn new_op_id() -> String {
    let mut b: [u8; 16] = rand::random();
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let hex: String = b.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

impl Replica {
    /// `core` must have been started as a replica.
    pub fn new(core: Core, transport: Arc<dyn Transport>, body_days: Option<i64>) -> Self {
        Replica {
            core,
            transport,
            body_days,
            changing: Default::default(),
            syncing: Default::default(),
            wake: Default::default(),
            checked: AtomicBool::new(false),
            open: Default::default(),
        }
    }

    /// Let the engine get files from the server by itself, such as the pictures
    /// inside a message that is opened.
    pub async fn lend_files(self: &Arc<Self>) {
        let replica = Arc::downgrade(self);
        let files = move |id: i64| -> Pin<Box<dyn Future<Output = Result<Vec<u8>>> + Send>> {
            let replica = replica.clone();
            Box::pin(async move {
                let gone = || CoreError::Network("the server isn't connected".into());
                let replica = replica.upgrade().ok_or_else(gone)?;
                replica.check_reachable().await.map_err(|_| gone())?;
                let bytes = replica.transport.attachment(id).await;
                bytes.map_err(|e| CoreError::Network(e.to_ipc_json()))
            })
        };
        self.core.set_remote_files(Arc::new(files)).await;
    }

    /// Let AI apps on this computer change things the way the interface does.
    pub async fn lend_commands(self: &Arc<Self>) -> Result<()> {
        let replica = Arc::downgrade(self);
        let run = move |command: &'static str,
                        args: Value|
              -> Pin<Box<dyn Future<Output = Result<Value>> + Send>> {
            let replica = replica.clone();
            Box::pin(async move {
                let replica = replica
                    .upgrade()
                    .ok_or_else(|| CoreError::Network("the server isn't connected".into()))?;
                match replica.dispatch(command, &args, Box::new(|_| {})).await {
                    Ok(reply) => Ok(serde_json::from_str(&reply)?),
                    // An AI app is told in words, not in the interface's codes.
                    Err(e) => Err(CoreError::Other(
                        serde_json::from_str::<Value>(&e)
                            .ok()
                            .and_then(|e| e["message"].as_str().map(str::to_owned))
                            .unwrap_or(e),
                    )),
                }
            })
        };
        self.core.lend_commands(Arc::new(run)).await
    }

    pub fn core(&self) -> &Core {
        &self.core
    }

    /// The server has news, or the connection is back.
    pub fn wake(&self) {
        self.wake.notify_one();
    }

    /// Run a command as [`dispatch`] does, on the copy or on the server.
    pub async fn dispatch(&self, command: &str, args: &Value, open_url: OpenUrl) -> Reply {
        let mut args = args.clone();
        self.current_ids(&mut args).await.map_err(ipc)?;
        match (command, policy(command)) {
            ("get_draft", _) => {
                let reply = dispatch(&self.core, command, &args, open_url).await?;
                self.opened(&args).await.map_err(ipc)?;
                Ok(reply)
            }
            (_, Some(Policy::OfflineOp)) => self.change(command, args, open_url).await,
            ("get_attachment" | "save_attachment", _) => {
                if let Some(id) = args["attachmentId"].as_i64() {
                    self.fetch_attachment(id).await?;
                }
                dispatch(&self.core, command, &args, open_url).await
            }
            ("get_body" | "prepare_compose_source", _) => {
                let here = dispatch(&self.core, command, &args, Box::new(|_| {})).await;
                let complete = here
                    .as_deref()
                    .ok()
                    .and_then(|r| serde_json::from_str::<Value>(r).ok())
                    .is_some_and(|m| m["bodyState"] == "cached");
                if complete {
                    return here;
                }
                match self.ask(command, &args, open_url).await {
                    Ok(reply) => reply,
                    // The headers are better than nothing.
                    Err(TransportError::Unreachable) => here,
                    Err(e) => Err(e.to_ipc_json()),
                }
            }
            ("search", _) => match self.ask(command, &args, open_url).await {
                Ok(reply) => reply,
                Err(TransportError::Unreachable) => {
                    dispatch(&self.core, command, &args, Box::new(|_| {})).await
                }
                Err(e) => Err(e.to_ipc_json()),
            },
            (_, Some(Policy::Online)) => {
                // The server has to know what was done here first.
                if self.core.db.read(|c| copy::waiting(c)).await.map_err(ipc)? > 0 {
                    self.sync().await.map_err(|e| e.to_ipc_json())?;
                    self.current_ids(&mut args).await.map_err(ipc)?;
                }
                let reply = self
                    .ask(command, &args, open_url)
                    .await
                    .map_err(|e| e.to_ipc_json())?;
                self.wake();
                reply
            }
            _ => dispatch(&self.core, command, &args, open_url).await,
        }
    }

    /// The interface may still use the id something had before the server knew
    /// it, or a draft whose edits continue in a copy.
    async fn current_ids(&self, args: &mut Value) -> Result<()> {
        let mut given = std::mem::take(args);
        *args = self
            .core
            .db
            .read(move |c| {
                map_ids(&mut given, &mut |kind, id| match id {
                    id if id < 0 => Ok(replication::resolve_id(c, "", kind, id)?.unwrap_or(id)),
                    id => Ok(id),
                })?;
                Ok(given)
            })
            .await?;
        Ok(())
    }

    /// A composer opened a draft: its edits start from the version here now.
    async fn opened(&self, args: &Value) -> Result<()> {
        let Some(id) = args["draftId"].as_i64() else {
            return Ok(());
        };
        let base = self.core.db.read(move |c| copy::draft_base(c, id)).await?;
        let mut open = self.open.lock().unwrap();
        open.moved.remove(&id);
        match base {
            Some(base) => open.base.insert(id, base),
            None => open.base.remove(&id),
        };
        Ok(())
    }

    // ---------- changes made here ----------

    async fn change(&self, command: &str, mut args: Value, open_url: OpenUrl) -> Reply {
        let _turn = self.changing.lock().await;
        let (wire, base) = self.prepare(command, &mut args).await.map_err(ipc)?;
        let op = Op {
            id: new_op_id(),
            command: match command {
                "set_settings" => PATCH_SETTINGS.into(),
                command => command.into(),
            },
            args: wire,
            at: now_ms(),
            creates: Vec::new(),
            base,
        };
        let id = op.id.clone();
        self.core
            .db
            .write(move |c| copy::begin(c, &op))
            .await
            .map_err(ipc)?;
        let reply =
            replication::as_op(id.clone(), dispatch(&self.core, command, &args, open_url)).await;
        // Also after an error: part of the change may have been made.
        self.core
            .db
            .write(move |c| copy::settle(c, &id))
            .await
            .map_err(ipc)?;
        if command == "reopen_draft" && reply.is_ok() {
            self.opened(&args).await.map_err(ipc)?;
        }
        self.wake();
        reply
    }

    /// Complete a command's arguments, and give their form for the server and
    /// the draft version they are based on.
    async fn prepare(&self, command: &str, args: &mut Value) -> Result<(Value, Option<String>)> {
        let mut base = None;
        let mut files = None;
        if matches!(command, "save_draft" | "queue_send")
            && let Some(fields) = args.get_mut("args").and_then(Value::as_object_mut)
        {
            if let Some(id) = fields.get("draftId").and_then(Value::as_i64) {
                let moved = self.open.lock().unwrap().moved.get(&id).copied();
                let id = moved.unwrap_or(id);
                fields.insert("draftId".into(), id.into());
                let opened = self.open.lock().unwrap().base.get(&id).cloned();
                base = match opened {
                    Some(base) => Some(base),
                    None => self.core.db.read(move |c| copy::draft_base(c, id)).await?,
                };
            }
            if command == "save_draft" {
                files = Some(self.keep_files(fields).await?);
            } else if fields.get("sendAt").is_none_or(Value::is_null) {
                // Both sides must agree on when the undo time ends.
                let undo = self
                    .core
                    .get_settings()
                    .await?
                    .undo_send_seconds
                    .clamp(0, 300);
                fields.insert("sendAt".into(), (now_ms() + undo * 1000).into());
            }
        }
        let wire = match command {
            "set_settings" => {
                let before = serde_json::to_value(self.core.get_settings().await?)?;
                let changed: Map<String, Value> = args["settings"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(name, value)| {
                        !DEVICE_SETTINGS.contains(&name.as_str())
                            && before.get(name.as_str()) != Some(value)
                    })
                    .map(|(name, value)| (name.clone(), value.clone()))
                    .collect();
                json!({ "set": changed })
            }
            "undo_last" => {
                let ids = self.core.undoable().await?;
                let undo = self
                    .core
                    .db
                    .read(move |c| {
                        let mut undo = UndoArgs::default();
                        for id in ids {
                            match copy::op_of_action(c, id)? {
                                Some(op) if !undo.ops.contains(&op) => undo.ops.insert(0, op),
                                Some(_) => {}
                                None => undo.action_ids.push(id),
                            }
                        }
                        Ok(undo)
                    })
                    .await?;
                serde_json::to_value(undo)?
            }
            _ => {
                let mut wire = args.clone();
                if let Some(files) = files {
                    wire["args"]["attachments"] = serde_json::to_value(files)?;
                }
                // The name this device gave something still works after the
                // server was restored from before it knew it.
                self.core
                    .db
                    .read(move |c| {
                        map_ids(&mut wire, &mut |kind, id| match id {
                            id if id > 0 && kind != IdKind::Action => {
                                Ok(copy::local_name(c, kind, id)?.unwrap_or(id))
                            }
                            id => Ok(id),
                        })?;
                        Ok(wire)
                    })
                    .await?
            }
        };
        Ok((wire, base))
    }

    /// Store a draft's files by content and point the arguments at them.
    async fn keep_files(&self, fields: &mut Map<String, Value>) -> Result<Vec<BlobFile>> {
        let mut files = Vec::new();
        let mut kept = Vec::new();
        for file in fields
            .get("attachments")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let filename = file["filename"].as_str().unwrap_or_default().to_owned();
            let path = file["filePath"].as_str().unwrap_or_default();
            let blob = self.core.keep_as_blob(path).await?;
            kept.push(json!({ "filePath": self.core.blob_path(&blob), "filename": filename }));
            files.push(BlobFile {
                blob,
                filename,
                mime_type: None,
            });
        }
        fields.insert("attachments".into(), kept.into());
        Ok(files)
    }

    async fn ask(
        &self,
        command: &str,
        args: &Value,
        open_url: OpenUrl,
    ) -> std::result::Result<Reply, TransportError> {
        self.check_reachable().await?;
        let reply = self.transport.rpc(command, args, open_url).await;
        if reply.is_err() {
            self.checked.store(false, Ordering::Relaxed);
        }
        reply
    }

    async fn check_reachable(&self) -> std::result::Result<(), TransportError> {
        match self.check_server().await {
            Ok(()) => Ok(()),
            Err(SyncError::Transport(e)) => Err(e),
            Err(_) => Err(TransportError::Unreachable),
        }
    }

    async fn fetch_attachment(&self, id: i64) -> std::result::Result<(), String> {
        if self.core.attachment_is_here(id).await.map_err(ipc)? {
            return Ok(());
        }
        self.check_reachable().await.map_err(|e| e.to_ipc_json())?;
        let bytes = self
            .transport
            .attachment(id)
            .await
            .map_err(|e| e.to_ipc_json())?;
        self.core.store_attachment(id, &bytes).await.map_err(ipc)
    }

    /// Download a draft's files, so they can be opened here.
    pub async fn fetch_draft_files(&self, blobs: &[BlobId]) -> std::result::Result<(), SyncError> {
        for blob in blobs {
            if !self.core.has_blob(blob).await {
                let bytes = self.transport.get_blob(blob).await?;
                if !self.core.store_blob(blob, &bytes).await? {
                    return Err(CoreError::Other("a downloaded file is damaged".into()).into());
                }
            }
        }
        Ok(())
    }

    // ---------- exchanging ----------

    /// Hand over what waits, then take in what is new.
    pub async fn sync(&self) -> std::result::Result<Outcome, SyncError> {
        let _turn = self.syncing.lock().await;
        let mut result = self.exchange().await;
        let Ok(outcome) = &mut result else {
            self.checked.store(false, Ordering::Relaxed);
            return result;
        };
        for refused in &mut outcome.refused {
            match self.keep_text(&refused.op).await {
                Ok(kept) => refused.kept = kept,
                Err(e) => tracing::error!("keeping a refused draft failed: {e}"),
            }
        }
        // Drafts stay usable offline, and after leaving the server. A file that
        // doesn't come now is asked for next time.
        for file in self.core.missing_draft_files().await? {
            if let Err(e) = self.fetch_draft_files(&[file]).await {
                tracing::warn!("a draft's file isn't here yet: {}", e.to_ipc_json());
            }
        }
        result
    }

    /// The draft an edit was for is gone at the server, sent or deleted by
    /// another device. What was written goes on in a new one.
    async fn keep_text(&self, op: &Op) -> Result<bool> {
        let mut args = op.args.clone();
        self.current_ids(&mut args).await?;
        let Some(fields) = args.get_mut("args").and_then(Value::as_object_mut) else {
            return Ok(false);
        };
        let gone = fields.get("draftId").and_then(Value::as_i64);
        let Some(gone) = gone.filter(|_| op.command == "save_draft") else {
            return Ok(false);
        };
        let files: Vec<BlobFile> = fields
            .get("attachments")
            .map(|files| serde_json::from_value(files.clone()))
            .transpose()?
            .unwrap_or_default();
        let files: Vec<Value> = files
            .iter()
            .map(|f| json!({ "filePath": self.core.blob_path(&f.blob), "filename": f.filename }))
            .collect();
        let moved = self.open.lock().unwrap().moved.get(&gone).copied();
        // A later edit of the same draft belongs with the first.
        fields.insert("draftId".into(), json!(moved));
        fields.insert("attachments".into(), files.into());
        let saved = self
            .change("save_draft", args, Box::new(|_| {}))
            .await
            .map_err(CoreError::Other)?;
        let saved: Value = serde_json::from_str(&saved)?;
        if let Some(new) = saved["draftId"].as_i64() {
            let mut open = self.open.lock().unwrap();
            open.base.remove(&gone);
            open.moved.insert(gone, new);
        }
        Ok(true)
    }

    /// Stop at a server this copy doesn't belong to: its numbers and ids mean
    /// other things there.
    async fn check_server(&self) -> std::result::Result<(), SyncError> {
        if self.checked.load(Ordering::Relaxed) {
            return Ok(());
        }
        let id = self.transport.info().await?.server_id;
        if !self.core.db.write(move |c| copy::is_server(c, &id)).await? {
            return Err(TransportError::OtherServer.into());
        }
        self.checked.store(true, Ordering::Relaxed);
        Ok(())
    }

    async fn exchange(&self) -> std::result::Result<Outcome, SyncError> {
        self.check_server().await?;
        let mut outcome = Outcome::default();
        // A server that starts over needs the kept ops again: at most one more
        // round, since after it the positions agree.
        for _ in 0..3 {
            self.push(&mut outcome).await?;
            if self.pull().await? {
                return Ok(outcome);
            }
        }
        Err(CoreError::Other("the server keeps starting over".into()).into())
    }

    async fn push(&self, outcome: &mut Outcome) -> std::result::Result<(), SyncError> {
        loop {
            let ops = self
                .core
                .db
                .write(|c| copy::take(c, OPS_PER_REQUEST))
                .await?;
            if ops.is_empty() {
                return Ok(());
            }
            self.upload_files(&ops).await?;
            let replica = self.core.db.read(|c| copy::replica_id(c)).await?;
            let request = OpsRequest { replica, ops };
            let reply = self.transport.ops(&request).await?;
            let mut later = false;
            for result in &reply.results {
                if result.status == OpStatus::Retry {
                    later = true;
                    break;
                }
                let (answer, epoch) = (result.clone(), reply.epoch.clone());
                self.core
                    .db
                    .write(move |c| copy::answered(c, &answer, &epoch))
                    .await?;
                if let Some(c) = &result.conflict {
                    outcome.copies.push((c.draft_id, c.copy_id));
                    let mut open = self.open.lock().unwrap();
                    open.base.remove(&c.draft_id);
                    open.moved.insert(c.draft_id, c.copy_id);
                }
                if result.status == OpStatus::Rejected
                    && let Some(op) = request.ops.iter().find(|o| o.id == result.id)
                {
                    outcome.refused.push(Refused {
                        op: op.clone(),
                        code: result.error.as_ref().map_or("other", |e| &e.code).into(),
                        kept: false,
                    });
                }
            }
            let backed_up = reply.backed_up_seq;
            self.core
                .db
                .write(move |c| copy::drop_backed_up(c, backed_up))
                .await?;
            if later || reply.results.is_empty() {
                return Err(SyncError::Later);
            }
        }
    }

    async fn upload_files(&self, ops: &[Op]) -> std::result::Result<(), SyncError> {
        let mut sent = HashSet::new();
        for op in ops.iter().filter(|o| o.command == "save_draft") {
            let files: Vec<BlobFile> =
                serde_json::from_value(op.args["args"]["attachments"].clone()).unwrap_or_default();
            for file in files {
                // A file that only the server has came from there.
                if sent.insert(file.blob.clone()) && self.core.has_blob(&file.blob).await {
                    let bytes = self.core.blob_bytes(&file.blob).await?;
                    self.transport.put_blob(&file.blob, bytes).await?;
                }
            }
        }
        Ok(())
    }

    /// False: the server started over, and so must this copy.
    async fn pull(&self) -> std::result::Result<bool, SyncError> {
        loop {
            let (epoch, cursor) = self.core.db.read(|c| copy::position(c)).await?;
            let page = match self
                .transport
                .sync(epoch.as_deref(), cursor, self.body_days)
                .await
            {
                Ok(page) => page,
                Err(TransportError::Refused(e)) if e.code == ErrorCode::Reset => {
                    self.core.db.write(copy::reset).await?;
                    return Ok(false);
                }
                Err(e) => return Err(e.into()),
            };
            let more = page.more;
            let backed_up = page.backed_up_seq;
            let calendars = page.changes.iter().any(|c| c.table == "calendar_events");
            let stuck: Vec<_> = page
                .changes
                .iter()
                .filter(|c| c.table == "stuck_changes")
                .map(|c| {
                    let row = c.row.clone().map(Value::Object);
                    row.and_then(|row| serde_json::from_value(row).ok())
                })
                .collect();
            let thread_ids = self.core.db.write(move |c| copy::apply(c, &page)).await?;
            for change in stuck {
                self.core.bus.emit(CoreEvent::ChangeStuck(change));
            }
            if backed_up.is_some() {
                self.core
                    .db
                    .write(move |c| copy::drop_backed_up(c, backed_up))
                    .await?;
            }
            if !thread_ids.is_empty() {
                self.core.bus.emit(CoreEvent::MailUpdated { thread_ids });
            }
            if calendars {
                self.core
                    .bus
                    .emit(CoreEvent::CalendarUpdated { account_id: 0 });
            }
            if !more {
                return Ok(true);
            }
        }
    }

    /// Keep the copy up to date until the returned future is dropped. `report`
    /// hears about every round.
    pub async fn run(&self, report: impl Fn(&std::result::Result<Outcome, SyncError>)) {
        let mut wait = RETRY_FIRST;
        loop {
            let result = self.sync().await;
            report(&result);
            let pause = match &result {
                Ok(_) => {
                    wait = RETRY_FIRST;
                    PULL_EVERY
                }
                // Only the person can change that.
                Err(e) if e.needs_person() => {
                    self.wake.notified().await;
                    continue;
                }
                Err(_) => {
                    let now = wait;
                    wait = (wait * 2).min(RETRY_MOST);
                    now
                }
            };
            tokio::select! {
                _ = self.wake.notified() => {}
                _ = tokio::time::sleep(pause) => {}
            }
        }
    }
}

#[derive(Debug)]
pub enum SyncError {
    Transport(TransportError),
    /// The server asked to be given the next change later.
    Later,
    Local(CoreError),
}

impl SyncError {
    /// Trying again won't help until the person acts.
    pub fn needs_person(&self) -> bool {
        match self {
            SyncError::Transport(
                TransportError::CertificateChanged
                | TransportError::UntrustedCertificate
                | TransportError::OtherServer,
            ) => true,
            SyncError::Transport(TransportError::Refused(e)) => matches!(
                e.code,
                ErrorCode::Unauthorized | ErrorCode::OtherServer | ErrorCode::ProtocolUnsupported
            ),
            _ => false,
        }
    }

    pub fn to_ipc_json(&self) -> String {
        match self {
            SyncError::Transport(e) => e.to_ipc_json(),
            SyncError::Later => TransportError::Unreachable.to_ipc_json(),
            SyncError::Local(e) => e.to_ipc_json(),
        }
    }
}

impl From<TransportError> for SyncError {
    fn from(e: TransportError) -> Self {
        SyncError::Transport(e)
    }
}

impl From<CoreError> for SyncError {
    fn from(e: CoreError) -> Self {
        SyncError::Local(e)
    }
}
