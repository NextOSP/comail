//! Down: the server's rows, copied into each replica.
//!
//! The server gives every changed row a new sequence number (`seq`) and
//! remembers only the latest one per row, deletions included. A client asks
//! for everything after its cursor and gets each row *as it is now*, not a
//! history. Rows that change while a client pages move to a later page, so
//! none is missed, and a client that was away for a month downloads each row
//! once.
//!
//! Rules for a client:
//! - Apply a page and store its `next` in one transaction.
//! - Rows may arrive before rows they refer to. Only when `more` is false is
//!   the copy consistent.
//! - When a row clashes with another local row on a unique column, delete the
//!   local one: it changed too and comes later.
//! - Don't overwrite a row that an op still in the outbox touches. It is free
//!   again once the op is answered and the cursor has reached the answer's
//!   [`seq`](crate::ops::OpResult::seq).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Most rows a page may hold. Servers also cut a page at about 1 MiB.
pub const MAX_PAGE: u32 = 1000;

/// `GET /v1/sync?epoch=<epoch>&cursor=<cursor>&limit=<rows>&bodies=<days>`. A
/// new replica leaves `epoch` and `cursor` out. `bodies` limits the rows of
/// `message_bodies` to messages that many days old or newer, plus all drafts;
/// the client asks for older text when it is opened. Without it all are sent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPage {
    /// Changes when the server's sequence numbers start over: after it was
    /// restored from a backup, or dropped old deletions. A request with
    /// another epoch gets [`ErrorCode::Reset`](crate::error::ErrorCode::Reset).
    /// The client then sends every op it still holds again, answered ones that
    /// were not [backed up](crate::ops::OpsReply::backed_up_seq) included, and
    /// pulls from the start. Rows the new pull doesn't mention are deleted at
    /// its end. The outbox survives.
    pub epoch: String,
    /// The server's database version. Informational: unknown columns are
    /// ignored and missing ones keep their default.
    pub schema: i64,
    pub changes: Vec<Change>,
    /// The cursor for the next request. Never lower than the one sent.
    pub next: i64,
    /// More rows are waiting. False: this replica is up to `next`.
    pub more: bool,
    /// See [`crate::ops::OpsReply::backed_up_seq`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backed_up_seq: Option<i64>,
}

/// One row as it is now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    /// A table of the shared schema, or [`SETTINGS`]. Clients skip tables they
    /// don't know.
    pub table: String,
    /// The primary key's columns in order. Ids are the server's and are used
    /// as they are; they are always above 0.
    pub key: Vec<Value>,
    pub seq: i64,
    /// Column values, or `None` when the row was deleted. File paths, secrets
    /// and server bookkeeping are left out. A client keeps its own value in
    /// columns that are missing here.
    ///
    /// Rows of `draft_attachments` have one more entry, `blob`: the file's
    /// [`BlobId`](crate::blob::BlobId), or null when the server lost the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row: Option<Map<String, Value>>,
    /// Drafts only: names the draft's content. A client sends it back as
    /// [`Op::base`](crate::ops::Op::base).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

/// The table name of app settings. The key is one setting's name and the row
/// is `{"value": …}`. Settings that belong to a device (zoom, layout, MCP, open
/// at login, data folder) and secrets never appear.
pub const SETTINGS: &str = "settings";

/// Sent over `/v1/events` as event `sync` when there is something to pull.
/// Only a hint: events can be lost, so clients also pull on connecting and
/// every few minutes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncHint {
    pub epoch: String,
    pub seq: i64,
}

/// Name of the event that carries a [`SyncHint`].
pub const SYNC_EVENT: &str = "sync";

/// A message on `/v1/events`: an engine event with its usual payload, or
/// [`SYNC_EVENT`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub event: String,
    pub payload: Value,
}
