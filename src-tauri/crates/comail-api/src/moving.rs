//! Moving this computer's data to a server and going on as its copy. The steps
//! and their order are in [`comail_protocol::moving`]; what must survive a
//! crash is in [`comail_core::moving::local`].

use crate::connection::Connection;
use crate::replica::{Replica, SyncError, Transport, TransportError};
use async_trait::async_trait;
use comail_core::config::Paths;
use comail_core::db::{Db, DbOptions};
use comail_core::error::CoreError;
use comail_core::moving::local::{Collected, HeldSend, OpenMove, Stage, changed_since};
use comail_core::moving::{digest, secrets_proof};
use comail_core::replication::schema;
use comail_core::{Core, data_location};
use comail_protocol::blob::BlobId;
use comail_protocol::error::ErrorCode;
use comail_protocol::moving::{
    MoveBegin, MoveBundle, MoveCommit, MoveSecrets, MoveState, MoveStatus, MovedDraft,
};
use comail_protocol::secret::Secret;
use rusqlite::OptionalExtension;
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

/// How long changes may take to reach the mail provider before a move begins.
const SETTLE: Duration = Duration::from_secs(30);
/// How often the upload is repeated because something changed meanwhile.
const ROUNDS: usize = 5;
const ASK_FIRST: Duration = Duration::from_secs(2);
const ASK_MOST: Duration = Duration::from_secs(60);

type Answer = Result<MoveStatus, TransportError>;

/// The `/v1/move` requests.
#[async_trait]
pub trait MoveTransport: Send + Sync {
    async fn begin(&self, begin: &MoveBegin) -> Answer;
    async fn status(&self, id: &str) -> Answer;
    async fn bundle(&self, id: &str, bundle: &MoveBundle) -> Answer;
    async fn secrets(&self, id: &str, secrets: &MoveSecrets) -> Answer;
    async fn commit(&self, id: &str, commit: &MoveCommit) -> Answer;
    async fn cancel(&self, id: &str) -> Answer;
    async fn abandon(&self, id: &str) -> Answer;
    async fn put_file(&self, id: &BlobId, bytes: Vec<u8>) -> Result<(), TransportError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    #[default]
    Idle,
    Pausing,
    Uploading,
    Confirming,
    Switching,
    Done,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Problem {
    pub code: String,
    pub message: String,
}

/// `ServerMoveProgress` of the interface.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub phase: Phase,
    pub done: usize,
    pub total: usize,
    pub can_cancel: bool,
    pub error: Option<Problem>,
    pub held: Vec<HeldSend>,
    pub backup_path: Option<String>,
}

/// What the person wants while a move runs.
#[derive(Default)]
pub struct Wish {
    state: AtomicU8,
    changed: tokio::sync::Notify,
}

const CANCEL: u8 = 1;
const GIVE_UP: u8 = 2;

impl Wish {
    /// Stop and undo, as long as the server wasn't asked to take over.
    pub fn cancel(&self) {
        self.set(CANCEL);
    }

    /// Stop waiting for the server's answer.
    pub fn give_up(&self) {
        self.set(GIVE_UP);
    }

    fn set(&self, wish: u8) {
        self.state.store(wish, Ordering::SeqCst);
        self.changed.notify_one();
    }

    fn is(&self, wish: u8) -> bool {
        self.state.load(Ordering::SeqCst) == wish
    }
}

/// How the uploading and handing over ended. Except after `Moved`, everything
/// is undone and sending has resumed.
#[derive(Debug)]
pub enum End {
    /// The server owns the data. Next: [`Mover::switch`].
    Moved,
    Cancelled,
    Failed(Problem),
}

enum Stop {
    Cancelled,
    Failed(Problem),
}

fn problem(code: &str, message: impl Into<String>) -> Problem {
    Problem {
        code: code.into(),
        message: message.into(),
    }
}

impl From<CoreError> for Stop {
    fn from(e: CoreError) -> Self {
        Stop::Failed(problem(e.code(), e.to_string()))
    }
}

impl From<TransportError> for Stop {
    fn from(e: TransportError) -> Self {
        Stop::Failed(transport_problem(&e))
    }
}

fn transport_problem(e: &TransportError) -> Problem {
    if *e == TransportError::Unreachable {
        return problem("unreachable", "the server can't be reached");
    }
    let json: Value = serde_json::from_str(&e.to_ipc_json()).unwrap_or(Value::Null);
    problem(
        json["code"].as_str().unwrap_or("internal"),
        json["message"].as_str().unwrap_or_default(),
    )
}

pub struct Mover<'a> {
    pub core: &'a Core,
    pub server: &'a dyn MoveTransport,
    pub computer_name: String,
    pub wish: &'a Wish,
    /// Every command that changes something holds this for reading. The move
    /// holds it for writing while it hands over, so nothing changes between
    /// the last look at the data and the switch.
    pub changes: &'a tokio::sync::RwLock<()>,
    pub report: &'a (dyn Fn(Progress) + Send + Sync),
    pub ask_first: Duration,
}

/// Held from the last look at the data until the switch is over.
pub type Still<'a> = tokio::sync::RwLockWriteGuard<'a, ()>;

impl<'a> Mover<'a> {
    pub fn new(
        core: &'a Core,
        server: &'a dyn MoveTransport,
        computer_name: String,
        wish: &'a Wish,
        changes: &'a tokio::sync::RwLock<()>,
        report: &'a (dyn Fn(Progress) + Send + Sync),
    ) -> Self {
        Mover {
            core,
            server,
            computer_name,
            wish,
            changes,
            report,
            ask_first: ASK_FIRST,
        }
    }

    fn at(&self, phase: Phase, done: usize, total: usize) {
        (self.report)(Progress {
            phase,
            done,
            total,
            can_cancel: matches!(phase, Phase::Pausing | Phase::Uploading | Phase::Confirming),
            ..Progress::default()
        });
    }

    fn check_wish(&self) -> Result<(), Stop> {
        match self.wish.is(CANCEL) {
            true => Err(Stop::Cancelled),
            false => Ok(()),
        }
    }

    /// Move everything. With `Moved` comes the lock to keep until the switch.
    pub async fn run(&self) -> (End, Option<Still<'a>>) {
        let id = random_hex(16);
        self.at(Phase::Pausing, 0, 0);
        if let Err(e) = self.core.begin_move(&id).await {
            return (End::Failed(problem("busy", e.to_string())), None);
        }
        let (bundle, commit, still) = match self.hand_in(&id).await {
            Ok(ready) => ready,
            Err(stop) => return (self.undo(&id, stop).await, None),
        };
        self.at(Phase::Switching, 0, 0);
        let noted = self
            .core
            .committing_move(&id, &bundle, &commit.bundle_digest, &commit.secrets_proof)
            .await;
        if let Err(e) = noted {
            return (self.undo(&id, e.into()).await, None);
        }
        self.conclude(&id, commit, Some(still)).await
    }

    /// Go on after a restart. `None`: no move was under way.
    pub async fn resume(&self) -> Result<Option<(End, Option<Still<'a>>)>, CoreError> {
        let Some(open) = self.core.open_move().await? else {
            return Ok(None);
        };
        Ok(Some(match open.stage {
            Stage::Preparing => {
                let stop = Stop::Failed(problem("internal", "the app was closed during the move"));
                (self.undo(&open.id, stop).await, None)
            }
            Stage::Committing => {
                let commit = MoveCommit {
                    bundle_digest: open.bundle_digest,
                    secrets_proof: open.secrets_proof,
                };
                self.conclude(&open.id, commit, None).await
            }
        }))
    }

    /// Upload until the server has exactly what is here, and nothing can change.
    async fn hand_in(&self, id: &str) -> Result<(MoveBundle, MoveCommit, Still<'a>), Stop> {
        if !self.core.settle_actions(SETTLE).await? {
            return Err(Stop::Failed(problem(
                "busy",
                "some changes haven't reached the mail provider yet",
            )));
        }
        self.check_wish()?;
        self.server
            .begin(&MoveBegin {
                id: id.to_owned(),
                computer_name: self.computer_name.clone(),
            })
            .await?;
        let mut uploaded = HashSet::new();
        for _ in 0..ROUNDS {
            let commit = self.upload(id, &mut uploaded).await?;
            self.at(Phase::Confirming, 0, 0);
            self.check_wish()?;
            let still = tokio::time::timeout(Duration::from_secs(10), self.changes.write()).await;
            let Ok(still) = still else {
                continue;
            };
            if self.core.settle_actions(Duration::from_secs(5)).await? {
                let now = self.core.collect_move().await?;
                let secrets = self.core.collect_move_secrets(&now.bundle).await?;
                if digest(&now.bundle)? == commit.bundle_digest
                    && secrets_proof(&commit.nonce, &secrets)? == commit.secrets_proof
                {
                    self.check_wish()?;
                    let commit = MoveCommit {
                        bundle_digest: commit.bundle_digest,
                        secrets_proof: commit.secrets_proof,
                    };
                    return Ok((now.bundle, commit, still));
                }
            }
        }
        Err(Stop::Failed(problem(
            "busy",
            "the data kept changing during the move",
        )))
    }

    async fn upload(&self, id: &str, uploaded: &mut HashSet<BlobId>) -> Result<Uploaded, Stop> {
        let Collected { bundle, files } = self.core.collect_move().await?;
        // The files, the data and the secrets.
        let total = files.len() + 2;
        self.at(Phase::Uploading, 0, total);
        for (done, (blob, path)) in files.iter().enumerate() {
            self.check_wish()?;
            if !uploaded.contains(blob) {
                let bytes = self
                    .core
                    .db
                    .files()
                    .read(path)
                    .await
                    .map_err(CoreError::from)?;
                self.server.put_file(blob, bytes).await?;
                uploaded.insert(blob.clone());
            }
            self.at(Phase::Uploading, done + 1, total);
        }
        self.server.bundle(id, &bundle).await?;
        self.at(Phase::Uploading, total - 1, total);
        self.check_wish()?;
        let values = self.core.collect_move_secrets(&bundle).await?;
        let nonce = Secret::new(random_hex(32));
        let proof = secrets_proof(&nonce, &values)?;
        let secrets = MoveSecrets {
            nonce: nonce.clone(),
            values,
        };
        let status = self.server.secrets(id, &secrets).await?;
        let bundle_digest = digest(&bundle)?;
        let receipt = status.receipt;
        for missing in &receipt.missing_blobs {
            uploaded.retain(|b| b.as_str() != missing.as_str());
        }
        if receipt.bundle_digest.as_ref() != Some(&bundle_digest)
            || receipt.secrets_proof.as_ref() != Some(&proof)
            || !receipt.missing_blobs.is_empty()
        {
            return Err(Stop::Failed(problem(
                "internal",
                "the server didn't store what was sent",
            )));
        }
        self.at(Phase::Uploading, total, total);
        Ok(Uploaded {
            bundle_digest,
            secrets_proof: proof,
            nonce,
        })
    }

    /// Nothing was handed over: put everything back.
    async fn undo(&self, id: &str, stop: Stop) -> End {
        // If this doesn't arrive the server forgets the upload after a day.
        let _ = tokio::time::timeout(Duration::from_secs(15), self.server.cancel(id)).await;
        self.resume_sending().await;
        match stop {
            Stop::Cancelled => End::Cancelled,
            Stop::Failed(problem) => End::Failed(problem),
        }
    }

    /// Local sending must come back, whatever the database says at first.
    async fn resume_sending(&self) {
        let mut wait = Duration::from_millis(200);
        while let Err(e) = self.core.resume_sending().await {
            tracing::error!("resuming local sending failed, trying again: {e}");
            tokio::time::sleep(wait).await;
            wait = (wait * 2).min(ASK_MOST);
        }
    }

    /// Ask the server to take over until it is certain whether it did.
    async fn conclude(
        &self,
        id: &str,
        commit: MoveCommit,
        mut still: Option<Still<'a>>,
    ) -> (End, Option<Still<'a>>) {
        let mut wait = self.ask_first;
        loop {
            // Repeating it is harmless. It also settles a first request that
            // is still on its way.
            let trouble = match self.server.commit(id, &commit).await {
                Ok(status) if status.state == MoveState::Committed => {
                    let still = match still {
                        Some(still) => still,
                        None => self.changes.write().await,
                    };
                    return (End::Moved, Some(still));
                }
                // Not taken over, and after a cancel it never will be.
                Ok(_) => problem("internal", "the server didn't take over"),
                Err(TransportError::Refused(e)) if e.code == ErrorCode::WrongState => {
                    match self.server.cancel(id).await {
                        Ok(status) if status.state == MoveState::Cancelled => {
                            drop(still);
                            self.resume_sending().await;
                            return (
                                End::Failed(problem("internal", "the server refused the move")),
                                None,
                            );
                        }
                        _ => problem("unreachable", "the server's answer is missing"),
                    }
                }
                // Also when it doesn't know the move: it may have been put back
                // from a backup after it took over.
                Err(e) => transport_problem(&e),
            };
            // This may take long. The person goes on working meanwhile.
            still = None;
            let held = self.core.hold_moved().await.unwrap_or_else(|e| {
                tracing::error!("holding the moved messages failed: {e}");
                Vec::new()
            });
            (self.report)(Progress {
                phase: Phase::Switching,
                error: Some(match trouble.code.as_str() {
                    "not_found" | "internal" | "busy" | "storage_full" => {
                        problem("unreachable", trouble.message)
                    }
                    _ => trouble,
                }),
                held,
                ..Progress::default()
            });
            tokio::select! {
                () = self.wish.changed.notified() => {}
                () = tokio::time::sleep(wait) => {}
            }
            wait = (wait * 2).min(ASK_MOST);
            if self.wish.is(GIVE_UP) {
                match self.core.give_up_move().await {
                    Ok(_) => {
                        return (
                            End::Failed(problem("gave_up", "the person stopped waiting")),
                            None,
                        );
                    }
                    Err(e) => tracing::error!("giving up the move failed: {e}"),
                }
            }
        }
    }
}

struct Uploaded {
    bundle_digest: String,
    secrets_proof: String,
    nonce: Secret,
}

/// Tell the server to discard moves the person gave up on.
pub async fn discard_given_up(core: &Core, server: &dyn MoveTransport) -> Result<(), CoreError> {
    for id in core.moves_given_up().await? {
        if server.abandon(&id).await.is_ok() {
            core.forget_move(&id).await?;
        }
    }
    Ok(())
}

/// Setting: the folder with the data from before the move.
pub const BACKUP: &str = "server_backup";

pub async fn remembered(core: &Core, key: &'static str) -> Result<Option<String>, CoreError> {
    core.db
        .read(move |c| {
            Ok(c.query_row(
                "SELECT value FROM app_settings WHERE key = ?1",
                [key],
                |r| r.get(0),
            )
            .optional()?)
        })
        .await
}

pub async fn remember(core: &Core, key: &'static str, value: String) -> Result<(), CoreError> {
    core.db
        .write(move |c| {
            c.execute(
                "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT DO UPDATE SET value = excluded.value",
                [key, &value],
            )?;
            Ok(())
        })
        .await
}

/// Set once this device's own settings have come over from the old data.
const DEVICE_SETTINGS_KEPT: &str = "device_settings_kept";

async fn keep_device_settings(core: &Core, before: Map<String, Value>) -> Result<(), CoreError> {
    core.db
        .write(move |c| {
            let tx = c.transaction()?;
            schema::keep_device_settings(&tx, &before)?;
            tx.commit()?;
            Ok(())
        })
        .await?;
    remember(core, DEVICE_SETTINGS_KEPT, "1".into()).await
}

/// Copies made by 0.2.72 started with default settings for this device. The
/// old ones are still in the backup.
pub async fn restore_device_settings(core: &Core, options: DbOptions) -> Result<(), CoreError> {
    if remembered(core, DEVICE_SETTINGS_KEPT).await?.is_some() {
        return Ok(());
    }
    let Some(backup) = remembered(core, BACKUP).await? else {
        return Ok(());
    };
    let file = Paths::at(backup.into()).db_file();
    let before = tokio::task::spawn_blocking(move || Db::device_settings(&file, options))
        .await
        .map_err(|e| CoreError::Other(e.to_string()))??;
    keep_device_settings(core, before).await
}

/// Starts the engine of a copy in a folder.
pub type StartCopy<'a> = &'a (dyn Fn(Paths) -> Starting + Send + Sync);
pub type Starting =
    std::pin::Pin<Box<dyn Future<Output = comail_core::error::Result<Core>> + Send>>;

/// Build the copy beside the old data, with everything pulled once and what
/// was written here since the move. Nothing in the old data changes. `backup`
/// is where that will go.
pub async fn build_copy(
    old: &Core,
    data_dir: &Path,
    backup: &Path,
    connection: &Connection,
    transport: Arc<dyn Transport>,
    start: StartCopy<'_>,
) -> Result<(), SyncError> {
    let staging = staging_dir(data_dir);
    // Left by an attempt that was interrupted. It never sent anything: what is
    // written into it goes to the server only after the switch.
    match std::fs::remove_dir_all(&staging) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            return Err(CoreError::from(e).into());
        }
        _ => {}
    }
    let core = start(Paths::at(staging)).await?;
    let result = match remember(&core, BACKUP, backup.to_string_lossy().into_owned()).await {
        Ok(()) => fill_copy(old, &core, connection, transport).await,
        Err(e) => Err(e.into()),
    };
    let stopped = core.shutdown(Duration::from_secs(20)).await;
    core.db.close().await?;
    result?;
    match stopped {
        true => Ok(()),
        false => Err(CoreError::Other("the new copy didn't close".into()).into()),
    }
}

async fn fill_copy(
    old: &Core,
    core: &Core,
    connection: &Connection,
    transport: Arc<dyn Transport>,
) -> Result<(), SyncError> {
    connection.save(core).await?;
    let copy = Replica::new(core.clone(), transport, None);
    copy.sync().await?;
    let device = old.db.read(|c| schema::device_settings(c)).await?;
    keep_device_settings(core, device).await?;
    let Some(open) = old.open_move().await? else {
        return Ok(());
    };
    let now = old.collect_move().await?;
    let ids = now.bundle.accounts.iter().map(|a| a.id).collect();
    core.forget_later(ids).await?;
    let there: HashMap<String, i64> = core
        .db
        .read(|c| {
            Ok(comail_core::db::repo::accounts::list(c)?
                .into_iter()
                .map(|a| (a.email.to_lowercase(), a.id))
                .collect())
        })
        .await?;
    let accounts: BTreeMap<i64, i64> = now
        .bundle
        .accounts
        .iter()
        .filter_map(|a| Some((a.id, *there.get(&a.email.to_lowercase())?)))
        .collect();
    for draft in written_since(&open, &now)? {
        let mut args = draft.args.clone();
        let Some(account) = args
            .get("accountId")
            .and_then(Value::as_i64)
            .and_then(|id| accounts.get(&id))
        else {
            continue;
        };
        let files: Vec<Value> = draft
            .attachments
            .iter()
            .map(|f| json!({ "filePath": now.files.get(&f.blob), "filename": f.filename }))
            .collect();
        args.insert("accountId".into(), json!(account));
        args.insert("draftId".into(), Value::Null);
        args.insert("inReplyToMessageId".into(), Value::Null);
        args.insert("attachments".into(), json!(files));
        let saved = run(&copy, "save_draft", json!({ "args": args })).await?;
        if let Some(send) = draft.scheduled {
            let args = json!({ "args": { "draftId": saved["draftId"], "sendAt": send.send_at,
                                         "followUpAt": send.follow_up_at } });
            run(&copy, "queue_send", args).await?;
        }
    }
    Ok(())
}

fn written_since(open: &OpenMove, now: &Collected) -> Result<Vec<MovedDraft>, CoreError> {
    changed_since(open, &now.bundle)
}

async fn run(copy: &Replica, command: &str, args: Value) -> Result<Value, CoreError> {
    let text = copy
        .dispatch(command, &args, Box::new(|_| {}))
        .await
        .map_err(CoreError::Other)?;
    Ok(serde_json::from_str(&text)?)
}

fn staging_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(".server-copy")
}

/// Put the copy in the old data's place. Both engines must be closed. The old
/// data goes to `backup`, a new folder. After a crash
/// [`data_location::finish_swap`] completes it.
pub fn switch(data_dir: &Path, backup: &Path) -> Result<(), CoreError> {
    data_location::swap(data_dir, &staging_dir(data_dir), backup)
}

fn random_hex(bytes: usize) -> String {
    (0..bytes)
        .map(|_| format!("{:02x}", rand::random::<u8>()))
        .collect()
}
