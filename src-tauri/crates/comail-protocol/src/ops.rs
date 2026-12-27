//! Up: what the person did, replayed on the server.
//!
//! An app applies a change to its replica and saves the op in the same
//! transaction, then hands ops over in the order they were made. It has at
//! most one [`OpsRequest`] under way, so the server sees them in that order.
//! Retrying is always safe: the server stores each op's id together with its
//! effect and answers a repeated id with the first answer.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Most ops in one request.
pub const MAX_OPS: usize = 100;

/// `POST /v1/ops`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsRequest {
    /// Names the replica: random, made with its database. Local ids and op ids
    /// belong to it, not to the login, so an app that has to sign in again goes
    /// on with the same outbox, and a reinstalled app can't be mistaken for its
    /// former self.
    pub replica: String,
    /// Oldest first.
    pub ops: Vec<Op>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Op {
    /// A random UUID (version 4, lowercase), made with the op and never reused.
    pub id: String,
    /// A command the shared command list marks as usable offline, or
    /// [`PATCH_SETTINGS`]. Anything else is rejected.
    pub command: String,
    /// The command's usual arguments, with these differences:
    /// - ids of things made offline are negative (see `creates`);
    /// - `save_draft` lists its `attachments` as [`crate::blob::BlobFile`];
    /// - `queue_send` always has `sendAt`, the moment the undo time ends or the
    ///   chosen time;
    /// - `undo_last` is an [`UndoArgs`], since "last" may be another device's by
    ///   now.
    pub args: Value,
    /// When the person did it, by the device's clock (ms since 1970). The
    /// server treats a time in its future as now.
    pub at: i64,
    /// Local ids for what this op makes, in the order it makes them. The
    /// server remembers which id each became, for this replica, so later ops
    /// may go on using the local one. Local ids are negative and a replica
    /// never reuses one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub creates: Vec<LocalId>,
    /// `save_draft` and `queue_send` of an existing draft: the
    /// [`digest`](crate::sync::Change::digest) of the version the person
    /// started from. When the server's draft has changed since, and not by
    /// this replica, both versions are kept: see [`OpResult::conflict`]. A
    /// `queue_send` never sends a version the person hasn't seen: it is
    /// rejected with code [`DRAFT_CHANGED`], and the draft stays a draft.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalId {
    pub kind: IdKind,
    /// Below 0.
    pub id: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum IdKind {
    /// A draft (a row of `messages`).
    Draft,
    /// A conversation. A draft that starts one makes both.
    Thread,
    /// A queued action: what `cancel_send`, `send_now` and `undo_last` name.
    Action,
    /// A calendar event.
    Event,
}

/// The arguments of `undo_last`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoArgs {
    /// Ids of ops of this replica: everything they queued is undone. One op can
    /// queue a different number of actions on the server than on the device.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ops: Vec<String>,
    /// Actions that came from the server.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub action_ids: Vec<i64>,
}

/// [`OpError::code`] of a `queue_send` whose draft was changed elsewhere.
pub const DRAFT_CHANGED: &str = "draft_changed";

/// The command that changes settings: `args` is a [`SettingsPatch`]. It takes
/// the place of `set_settings`, which would overwrite what other devices
/// changed.
pub const PATCH_SETTINGS: &str = "patch_settings";

/// Changes single settings. For each one the latest [`Op::at`] wins, whatever
/// order the ops arrive in; on a tie, the one that arrives last.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsPatch {
    pub set: Map<String, Value>,
}

/// The reply to [`OpsRequest`]. It has a result for each op up to the first
/// one with [`OpStatus::Retry`], in the order sent. Ops without a result were
/// not looked at.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpsReply {
    /// See [`crate::sync::SyncPage::epoch`].
    pub epoch: String,
    pub results: Vec<OpResult>,
    /// Everything up to this `seq` is in a backup outside the server. A client
    /// keeps answered ops until then, in case the server is restored without
    /// them. `None`: this server makes no such promise, and an answered op may
    /// be dropped at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backed_up_seq: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpResult {
    pub id: String,
    pub status: OpStatus,
    /// `Applied`: the command's reply, with the server's ids.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub reply: Value,
    /// The server's sequence number after the op. Its rows are in the replica
    /// once the cursor has reached it.
    pub seq: i64,
    /// What the local ids in [`Op::creates`] became. The client renames them
    /// in its replica and its outbox.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ids: Vec<NewId>,
    /// The draft had changed elsewhere. The op's version was saved as a new
    /// draft, and the other version was left alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict: Option<DraftConflict>,
    /// `queue_send`: the message arrived after its time, so it goes out now.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub late: bool,
    /// `Rejected` and `Retry`: why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<OpError>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OpStatus {
    /// Done, now or by an earlier copy of the request.
    Applied,
    /// It can't be done, now or later (for example, the thread is gone). This
    /// answer is stored too. The client drops the op, takes the server's rows
    /// and tells the person when something they wrote is affected.
    Rejected,
    /// Nothing was done. Send it again later, with everything after it.
    Retry,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewId {
    pub kind: IdKind,
    pub local: i64,
    pub id: i64,
}

/// Later ops in the *same request* that name `draft_id` were applied to
/// `copy_id`. The client changes the ones it hasn't sent, and an open composer,
/// in the same way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftConflict {
    pub draft_id: i64,
    pub copy_id: i64,
}

/// The same shape as every other error the interface translates. `code` is an
/// [`ErrorCode`](crate::error::ErrorCode) in its JSON form or one of the
/// engine's own codes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpError {
    pub code: String,
    pub message: String,
}
