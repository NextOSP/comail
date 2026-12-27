//! Moving a computer's mail to the server.
//!
//! Mail itself isn't uploaded: the server downloads it from the mail provider.
//! What only the computer knows is uploaded, and things that belong to a
//! message name it by its Message-ID and take effect when the server has it.
//!
//! The steps, in order:
//! 1. The computer stops sending and records that a move has begun.
//! 2. `POST /v1/move`, then the blobs, then the bundle. The server only keeps
//!    them; nothing is active.
//! 3. The secrets, and only over a connection whose certificate was checked
//!    and whose login was accepted. They are never written to a file or a log
//!    on either side, except into the server's encrypted store.
//! 4. The computer compares the [`MoveReceipt`] with what it sent.
//! 5. `commit`. From the moment this succeeds the server owns every scheduled
//!    send, and the computer never sends them again.
//! 6. The computer switches to a new replica and keeps its old database.
//!
//! `cancel` ends an open move and is refused with `wrong_state` once the move
//! is committed. Both can be repeated, and `cancel` works for an id the server
//! never saw, whose `POST /v1/move` it then refuses. `committed` and
//! `cancelled` are final but for one case, below. If the reply
//! to `commit` is lost, the computer asks for the status before it does
//! anything else. While it can't find out, it holds the messages that were
//! part of the move, since the server may be sending them.
//!
//! A server can stay silent for good. The person may then give up: the computer
//! keeps the held messages as drafts, never sends them by itself, and sends
//! `abandon` whenever the server answers again. `abandon` works in every state
//! and can be repeated. After a commit it cancels the scheduled sends of the
//! move that have not begun and removes the accounts the move added, with their
//! data; accounts that were there before stay. It can't take back what was
//! sent: see [`MoveStatus::already_sent`].

use crate::blob::BlobFile;
use crate::secret::Secret;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// `POST /v1/move`. Repeating it with the same id returns the current status.
/// A second move while another is open cancels the open one, unless that one
/// was committed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveBegin {
    /// A random UUID.
    pub id: String,
    pub computer_name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MoveState {
    /// Takes uploads. Forgotten, with its secrets, after a day.
    Open,
    /// The server owns the data. Final.
    Committed,
    /// Cancelled or abandoned. Nothing is kept, and a later `commit` is
    /// refused. Final.
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveStatus {
    pub id: String,
    pub state: MoveState,
    /// What the server read back from its own storage.
    #[serde(default)]
    pub receipt: MoveReceipt,
    /// After `abandon`: the scheduled drafts, by [`MovedDraft::id`], that the
    /// server had sent or begun to send.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub already_sent: Vec<i64>,
}

/// Proof of what is stored, computed from the stored copy and not from the
/// request.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveReceipt {
    /// SHA-256 (hex) of the bundle's canonical JSON: [`canonical`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_digest: Option<String>,
    /// HMAC-SHA-256 (hex) of the secrets' canonical JSON (the `values` map),
    /// keyed with the text of [`MoveSecrets::nonce`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secrets_proof: Option<String>,
    /// Blobs the bundle names that the server doesn't have. `commit` is
    /// refused until this is empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_blobs: Vec<String>,
    /// Addresses the person must sign in to again on the server, because the
    /// server uses another app registration than the computer did.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs_sign_in: Vec<String>,
}

/// `POST /v1/move/{id}/commit`. The server refuses with `wrong_state` when the
/// two values aren't what it has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveCommit {
    pub bundle_digest: String,
    pub secrets_proof: String,
}

/// Everything except secrets. Ids in here are the computer's; they only link
/// parts of the bundle to each other.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveBundle {
    pub accounts: Vec<MovedAccount>,
    /// The app registrations the computer's sign-ins belong to, by provider.
    #[serde(default)]
    pub oauth_clients: BTreeMap<String, String>,
    /// By name, without device settings and secrets.
    #[serde(default)]
    pub settings: Map<String, Value>,
    /// The Zoom app the computer is signed in with. The sign-in is a secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom_app: Option<String>,
    /// Changes to Zoom meetings that Zoom hasn't taken yet: rows of
    /// `zoom_changes`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub zoom_changes: Vec<Map<String, Value>>,
    /// Snippets, labels and inbox tabs as an exported settings file has them.
    #[serde(default)]
    pub snippets: Vec<Map<String, Value>>,
    #[serde(default)]
    pub labels: Vec<Map<String, Value>>,
    #[serde(default)]
    pub tabs: Vec<Map<String, Value>>,
    #[serde(default)]
    pub marks: Vec<MessageMark>,
    #[serde(default)]
    pub drafts: Vec<MovedDraft>,
}

/// An account already on the server (same address) keeps its settings there;
/// only what is attached to it is added.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MovedAccount {
    pub id: i64,
    pub email: String,
    /// The account's row, without `id` and `sync_state`.
    pub row: Map<String, Value>,
    /// Its color, short name, theme and signatures, as an exported settings
    /// file has them.
    #[serde(default)]
    pub prefs: Map<String, Value>,
    /// The person disconnected its calendar; signing in must not bring it back.
    #[serde(default)]
    pub calendar_off: bool,
    /// Rows of `caldav_config` and `carddav_config`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calendar: Option<Map<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contacts: Option<Map<String, Value>>,
    /// Rows of `calendars`: which are shown, their colors, the default.
    #[serde(default)]
    pub calendars: Vec<Map<String, Value>>,
}

/// Something attached to a message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageMark {
    /// [`MovedAccount::id`].
    pub account: i64,
    /// The Message-ID header.
    pub message_id: String,
    pub mark: Mark,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Mark {
    /// The conversation comes back at `wakeAt` (ms since 1970).
    #[serde(rename_all = "camelCase")]
    Snoozed { wake_at: i64 },
    /// A reminder if nobody replies.
    #[serde(rename_all = "camelCase")]
    FollowUp { remind_at: i64 },
    /// A label of [`MoveBundle::labels`], by its id there.
    Labeled { label: i64 },
    /// The conversation was put in a tab by hand.
    InTab { tab: String },
}

/// A draft, scheduled or not.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MovedDraft {
    pub id: i64,
    /// `save_draft`'s arguments without `draftId`, `inReplyToMessageId` and
    /// `attachments`. `accountId` is a [`MovedAccount::id`].
    pub args: Map<String, Value>,
    /// Its own Message-ID, when the provider's Drafts folder has a copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    /// The Message-IDs of the conversation it answers, the answered message
    /// last. The reply carries them even when the server doesn't have that
    /// message yet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<String>,
    #[serde(default)]
    pub attachments: Vec<BlobFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheduled: Option<Scheduled>,
    /// It may have been sent already; the person decides.
    #[serde(default)]
    pub unconfirmed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Scheduled {
    /// ms since 1970. When it has passed at `commit`, the message goes out at
    /// once.
    pub send_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow_up_at: Option<i64>,
}

/// `PUT /v1/move/{id}/secrets`. Sent after the bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveSecrets {
    /// 32 random bytes as hex, new for every upload.
    pub nonce: Secret,
    /// By the engine's credential name, `<account id>:<slot>`, where the id is
    /// a [`MovedAccount::id`] or 0; and `setting:<name>` for secret settings.
    pub values: BTreeMap<String, Secret>,
}

/// The bytes digests are made of: JSON without spaces, object keys sorted.
pub fn canonical<T: Serialize>(value: &T) -> serde_json::Result<Vec<u8>> {
    fn sort(value: Value) -> Value {
        match value {
            Value::Object(map) => {
                let sorted: BTreeMap<String, Value> =
                    map.into_iter().map(|(k, v)| (k, sort(v))).collect();
                Value::Object(sorted.into_iter().collect())
            }
            Value::Array(items) => Value::Array(items.into_iter().map(sort).collect()),
            other => other,
        }
    }
    serde_json::to_vec(&sort(serde_json::to_value(value)?))
}
