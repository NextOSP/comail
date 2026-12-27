//! Applies the changes devices made offline to the server's mailbox.
//!
//! Each op runs through [`dispatch`] like any command, exactly once: see
//! `comail_core::replication`.

use crate::{Policy, dispatch, policy};
use comail_core::Core;
use comail_core::error::{CoreError, Result};
use comail_core::models::{Settings, now_ms};
use comail_core::replication::{self, feed, inner, map_ids};
use comail_protocol::blob::{BlobFile, BlobId};
use comail_protocol::ops::{
    DRAFT_CHANGED, DraftConflict, IdKind, NewId, Op, OpError, OpResult, OpStatus, OpsReply,
    OpsRequest, PATCH_SETTINGS, SettingsPatch, UndoArgs,
};
use comail_protocol::sync::SyncPage;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};

/// Tries that fail for a passing reason before the op is given up, so one bad
/// op can't hold back everything after it.
const MAX_ATTEMPTS: i64 = 5;
/// A message this much past its time counts as late.
const LATE_MS: i64 = 60_000;

/// The server's side of syncing. Make one per [`Core`]; it applies ops one at a
/// time, whichever device they come from.
pub struct SyncServer {
    core: Core,
    turn: tokio::sync::Mutex<()>,
    /// Below 0: the host promises nothing.
    backed_up: AtomicI64,
}

struct Failure {
    error: OpError,
    temporary: bool,
}

impl Failure {
    fn new(code: &str, message: impl Into<String>) -> Self {
        Failure {
            error: OpError {
                code: code.into(),
                message: message.into(),
            },
            temporary: false,
        }
    }
}

fn is_temporary(code: &str) -> bool {
    matches!(code, "db" | "io" | "network" | "offline")
}

impl From<CoreError> for Failure {
    fn from(e: CoreError) -> Self {
        Failure {
            temporary: is_temporary(e.code()),
            ..Failure::new(e.code(), e.to_string())
        }
    }
}

/// Drafts whose edits go to a copy, within one request.
type Redirects = HashMap<i64, i64>;

impl SyncServer {
    /// `core` must have been started as a server's. `backed_up`: the number up
    /// to which the database is safe outside this machine, 0 when nothing is
    /// yet. With it devices keep their changes until [`Self::set_backed_up`]
    /// says they are safe. `None`: this host promises nothing, and they drop a
    /// change once it is answered.
    pub fn new(core: Core, backed_up: Option<i64>) -> Self {
        SyncServer {
            core,
            turn: tokio::sync::Mutex::new(()),
            backed_up: AtomicI64::new(backed_up.map_or(-1, |seq| seq.max(0))),
        }
    }

    /// The number of the latest change. Read it, then take the backup, then
    /// call [`Self::set_backed_up`] with it: the backup may hold more.
    pub async fn current_seq(&self) -> Result<i64> {
        self.core.db.read(|c| feed::last_seq(c)).await
    }

    pub fn set_backed_up(&self, seq: i64) {
        self.backed_up.fetch_max(seq, Ordering::Relaxed);
    }

    /// Remove uploaded files that no draft has used since `before` (ms). See
    /// [`Core::prune_blobs`]; this one also keeps out of the way of an op that
    /// is being applied.
    pub async fn prune_blobs(&self, before: i64) -> Result<usize> {
        let _turn = self.turn.lock().await;
        self.core.prune_blobs(before).await
    }

    fn backed_up(&self) -> Option<i64> {
        Some(self.backed_up.load(Ordering::Relaxed)).filter(|seq| *seq >= 0)
    }

    /// Answer `GET /v1/sync`. `None`: refuse with
    /// [`ErrorCode::Reset`](comail_protocol::error::ErrorCode::Reset).
    pub async fn page(&self, request: feed::PageRequest) -> Result<Option<SyncPage>> {
        let page = feed::page(&self.core.db, request).await?;
        Ok(page.map(|page| SyncPage {
            backed_up_seq: self.backed_up(),
            ..page
        }))
    }

    pub fn core(&self) -> &Core {
        &self.core
    }

    /// Answer `POST /v1/ops`. An error means the reply is lost,
    /// not the ops: the device sends them again.
    pub async fn apply(&self, request: OpsRequest) -> Result<OpsReply> {
        let OpsRequest { replica, ops } = request;
        let mut redirects = Redirects::new();
        let mut results = Vec::with_capacity(ops.len());
        for op in ops {
            // One op per turn, so a long queue doesn't hold up other devices.
            let turn = self.turn.lock().await;
            let result = self.apply_one(&replica, op, &mut redirects).await?;
            drop(turn);
            let stop = result.status == OpStatus::Retry;
            results.push(result);
            if stop {
                break;
            }
        }
        let epoch = self.core.db.read(|c| feed::epoch(c)).await?;
        Ok(OpsReply {
            epoch,
            results,
            backed_up_seq: self.backed_up(),
        })
    }

    async fn apply_one(
        &self,
        replica: &str,
        op: Op,
        redirects: &mut Redirects,
    ) -> Result<OpResult> {
        let contents: [u8; 32] = Sha256::digest(serde_json::to_vec(&op)?).into();
        let (id, by) = (op.id.clone(), replica.to_owned());
        let known = self
            .core
            .db
            .write(move |c| feed::begin(c, &id, &by, BlobId::from_digest(&contents).as_str()))
            .await?;
        let done = match known {
            feed::Known::Answered(result) => {
                if let Some(c) = &result.conflict {
                    redirects.insert(c.draft_id, c.copy_id);
                }
                return Ok(*result);
            }
            feed::Known::Reused => {
                return self
                    .result(
                        &op,
                        Err(Failure::new("op_reused", "this op id was used before")),
                    )
                    .await;
            }
            feed::Known::Interrupted => Ok(Value::Null),
            feed::Known::New { attempts } => {
                let done = self.run(replica, &op, redirects).await;
                let id = op.id.clone();
                let had_effect = self.core.db.read(move |c| feed::had_effect(c, &id)).await?;
                match done {
                    Err(f) if f.temporary && !had_effect && attempts + 1 < MAX_ATTEMPTS => {
                        let mut result = self.result(&op, Err(f)).await?;
                        result.status = OpStatus::Retry;
                        return Ok(result);
                    }
                    done => done,
                }
            }
        };
        let mut result = self.result(&op, done).await?;
        if result.status == OpStatus::Applied {
            self.describe(replica, &op, &mut result).await?;
            if let Some(c) = &result.conflict {
                redirects.insert(c.draft_id, c.copy_id);
            }
        }
        let (stored, by) = (result.clone(), replica.to_owned());
        let draft = result
            .ids
            .iter()
            .find(|i| i.kind == IdKind::Draft)
            .map(|i| i.id)
            .or(result.conflict.as_ref().map(|c| c.copy_id))
            .or(self.named_draft(replica, &op, redirects).await?);
        self.core
            .db
            .write(move |c| {
                let tx = c.transaction()?;
                for new in &stored.ids {
                    replication::remember_id(&tx, &by, new.kind, new.local, new.id)?;
                }
                if stored.status == OpStatus::Applied
                    && let Some(draft) = draft
                {
                    feed::remember_draft(&tx, &by, draft)?;
                }
                feed::finish(&tx, &stored)?;
                tx.commit()?;
                Ok(())
            })
            .await?;
        Ok(result)
    }

    async fn result(&self, op: &Op, done: std::result::Result<Value, Failure>) -> Result<OpResult> {
        let seq = self.core.db.read(|c| feed::last_seq(c)).await?;
        let (status, reply, error) = match done {
            Ok(reply) => (OpStatus::Applied, reply, None),
            Err(f) => (OpStatus::Rejected, Value::Null, Some(f.error)),
        };
        Ok(OpResult {
            id: op.id.clone(),
            status,
            reply,
            seq,
            ids: Vec::new(),
            conflict: None,
            late: false,
            error,
        })
    }

    /// Fill in what follows from the rows an applied op made. It reads only
    /// those, so it gives the same answer after an interruption.
    async fn describe(&self, replica: &str, op: &Op, result: &mut OpResult) -> Result<()> {
        let id = op.id.clone();
        let made = self
            .core
            .db
            .read(move |c| replication::created(c, &id))
            .await?;
        let mut left = made.clone();
        for local in &op.creates {
            if let Some(at) = left.iter().position(|m| m.kind == local.kind) {
                let new = left.remove(at);
                result.ids.push(NewId {
                    kind: local.kind,
                    local: local.id,
                    id: new.id,
                });
            }
        }
        match op.command.as_str() {
            "save_draft" => {
                let named = self.named_draft(replica, op, &Redirects::new()).await?;
                let made = made.iter().find(|m| m.kind == IdKind::Draft);
                if let (Some(draft_id), Some(copy)) = (named, made) {
                    result.conflict = Some(DraftConflict {
                        draft_id,
                        copy_id: copy.id,
                    });
                }
            }
            "queue_send" => {
                let at = inner(&op.args)["sendAt"].as_i64();
                let id = op.id.clone();
                let received = self
                    .core
                    .db
                    .read(move |c| feed::received_at(c, &id))
                    .await?;
                result.late = at.is_some_and(|at| at < received - LATE_MS);
            }
            _ => {}
        }
        Ok(())
    }

    /// The existing draft an op names, by the server's id.
    async fn named_draft(
        &self,
        replica: &str,
        op: &Op,
        redirects: &Redirects,
    ) -> Result<Option<i64>> {
        if !matches!(
            op.command.as_str(),
            "save_draft" | "reopen_draft" | "queue_send"
        ) {
            return Ok(None);
        }
        let Some(id) = inner(&op.args)["draftId"].as_i64() else {
            return Ok(None);
        };
        let by = replica.to_owned();
        let id = match id {
            id if id < 0 => {
                self.core
                    .db
                    .read(move |c| replication::resolve_id(c, &by, IdKind::Draft, id))
                    .await?
            }
            id => Some(id),
        };
        Ok(id.map(|id| redirects.get(&id).copied().unwrap_or(id)))
    }

    async fn run(
        &self,
        replica: &str,
        op: &Op,
        redirects: &Redirects,
    ) -> std::result::Result<Value, Failure> {
        // The server resolves ids first, so the commands see only its own.
        let (by, mut args, moved) = (replica.to_owned(), op.args.clone(), redirects.clone());
        let mut args = self
            .core
            .db
            .read(move |c| {
                map_ids(&mut args, &mut |kind, id| {
                    let id = match id {
                        id if id < 0 => replication::resolve_id(c, &by, kind, id)?
                            .ok_or_else(|| CoreError::NotFound("a local id".into()))?,
                        id => id,
                    };
                    Ok(match kind {
                        IdKind::Draft => moved.get(&id).copied().unwrap_or(id),
                        _ => id,
                    })
                })?;
                Ok(args)
            })
            .await?;
        let work: std::pin::Pin<
            Box<dyn Future<Output = std::result::Result<Value, Failure>> + Send>,
        > = match op.command.as_str() {
            PATCH_SETTINGS => {
                let at = op.at.min(now_ms());
                Box::pin(async move { self.patch_settings(args, at).await })
            }
            "undo_last" => Box::pin(async move { self.undo(args).await }),
            // It would overwrite settings other devices changed.
            "set_settings" => {
                return Err(Failure::new("invalid", "send patch_settings instead"));
            }
            command if policy(command) == Some(Policy::OfflineOp) => {
                match command {
                    "save_draft" => self.prepare_draft(replica, op, &mut args).await?,
                    "queue_send" => self.check_send(replica, op, &args).await?,
                    _ => {}
                }
                Box::pin(async move { self.dispatch(command, args).await })
            }
            command => {
                return Err(Failure::new(
                    "invalid",
                    format!("{command} is not an offline command"),
                ));
            }
        };
        replication::as_op(op.id.clone(), work).await
    }

    async fn dispatch(&self, command: &str, args: Value) -> std::result::Result<Value, Failure> {
        match dispatch(&self.core, command, &args, Box::new(|_| {})).await {
            Ok(reply) => Ok(serde_json::from_str(&reply).unwrap_or(Value::Null)),
            Err(text) => {
                let error: OpError = serde_json::from_str(&text)
                    .unwrap_or_else(|_| Failure::new("other", text).error);
                Err(Failure {
                    temporary: is_temporary(&error.code),
                    error,
                })
            }
        }
    }

    /// Point a draft's files at the uploaded ones, and turn an edit of a draft
    /// that changed elsewhere (or is gone, or on its way out) into a new draft.
    async fn prepare_draft(
        &self,
        replica: &str,
        op: &Op,
        args: &mut Value,
    ) -> std::result::Result<(), Failure> {
        let fields = args
            .get_mut("args")
            .and_then(Value::as_object_mut)
            .ok_or_else(|| Failure::new("invalid", "save_draft without args"))?;
        let mut files = Vec::new();
        for file in fields
            .get("attachments")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            // Never a path: that would let a device read the server's files.
            let file = BlobFile::deserialize(file)
                .map_err(|_| Failure::new("invalid", "an attachment is not a blob"))?;
            if !self.core.has_blob(&file.blob).await {
                return Err(Failure {
                    temporary: true,
                    ..Failure::new("missing_blob", "an attachment was not uploaded")
                });
            }
            files.push(json!({
                "filePath": self.core.blob_path(&file.blob),
                "filename": file.filename,
            }));
        }
        fields.insert("attachments".into(), files.into());
        if let Some(draft) = fields.get("draftId").and_then(Value::as_i64) {
            let (by, base) = (replica.to_owned(), op.base.clone());
            let in_place = self
                .core
                .db
                .read(move |c| {
                    Ok(feed::is_current(c, &by, draft, base.as_deref())?
                        && comail_core::is_editable_draft(c, draft)?)
                })
                .await?;
            if !in_place {
                fields.insert("draftId".into(), Value::Null);
            }
        }
        Ok(())
    }

    /// A message goes out only as the person who sent it saw it.
    async fn check_send(
        &self,
        replica: &str,
        op: &Op,
        args: &Value,
    ) -> std::result::Result<(), Failure> {
        let args = inner(args);
        if args["sendAt"].as_i64().is_none() {
            return Err(Failure::new("invalid", "queue_send without sendAt"));
        }
        let Some(draft) = args["draftId"].as_i64() else {
            return Err(Failure::new("invalid", "queue_send without draftId"));
        };
        let (by, base) = (replica.to_owned(), op.base.clone());
        let current = self
            .core
            .db
            .read(move |c| feed::is_current(c, &by, draft, base.as_deref()))
            .await?;
        if current {
            Ok(())
        } else {
            Err(Failure::new(
                DRAFT_CHANGED,
                "the draft was changed or sent from another device",
            ))
        }
    }

    async fn undo(&self, args: Value) -> std::result::Result<Value, Failure> {
        let undo: UndoArgs = serde_json::from_value(args)
            .map_err(|e| Failure::new("invalid", format!("undo_last: {e}")))?;
        let ids = self
            .core
            .db
            .read(move |c| {
                let mut ids = Vec::new();
                for op in undo.ops.iter().rev() {
                    ids.extend(feed::actions_of(c, op)?);
                }
                ids.extend(undo.action_ids);
                Ok(ids)
            })
            .await?;
        let undone = self.core.undo_actions(ids).await?;
        Ok(json!({ "undone": undone }))
    }

    async fn patch_settings(&self, args: Value, at: i64) -> std::result::Result<Value, Failure> {
        let patch: SettingsPatch = serde_json::from_value(args)
            .map_err(|e| Failure::new("invalid", format!("patch_settings: {e}")))?;
        let wanted: Vec<(String, Value)> = self
            .core
            .db
            .read(move |c| {
                let mut wanted = Vec::new();
                for (name, value) in patch.set {
                    let device_only = replication::schema::DEVICE_SETTINGS.contains(&name.as_str());
                    if !device_only && at >= feed::setting_time(c, &name)? {
                        wanted.push((name, value));
                    }
                }
                Ok(wanted)
            })
            .await?;
        if wanted.is_empty() {
            return Ok(Value::Null);
        }
        let mut all =
            serde_json::to_value(self.core.get_settings().await?).map_err(CoreError::from)?;
        for (name, value) in &wanted {
            all[name.as_str()] = value.clone();
        }
        let settings: Settings = serde_json::from_value(all)
            .map_err(|e| Failure::new("invalid", format!("patch_settings: {e}")))?;
        self.core.set_settings(settings).await?;
        // The change itself was stamped with the server's time.
        self.core
            .db
            .write(move |c| {
                for (name, _) in &wanted {
                    feed::set_setting_time(c, name, at)?;
                }
                Ok(())
            })
            .await?;
        Ok(Value::Null)
    }
}
