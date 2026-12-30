//! DTOs shared with the frontend. Field names serialize to camelCase to match
//! src/ipc/types.ts - keep the two files in sync.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Imap,
    Gmail,
    Microsoft,
    Emayler,
}

impl Provider {
    pub fn as_str(&self) -> &'static str {
        match self {
            Provider::Imap => "imap",
            Provider::Gmail => "gmail",
            Provider::Microsoft => "microsoft",
            Provider::Emayler => "emayler",
        }
    }
    pub fn from_str(s: &str) -> Self {
        match s {
            "gmail" => Provider::Gmail,
            "microsoft" => Provider::Microsoft,
            "emayler" => Provider::Emayler,
            _ => Provider::Imap,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AuthKind {
    Password,
    Oauth2,
}

impl AuthKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            AuthKind::Password => "password",
            AuthKind::Oauth2 => "oauth2",
        }
    }
    pub fn from_str(s: &str) -> Self {
        if s == "oauth2" {
            AuthKind::Oauth2
        } else {
            AuthKind::Password
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: i64,
    pub email: String,
    pub display_name: Option<String>,
    pub provider: Provider,
    pub auth_kind: AuthKind,
    pub sync_state: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImapSecurity {
    #[default]
    Tls,
    Starttls,
}

impl ImapSecurity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tls => "tls",
            Self::Starttls => "starttls",
        }
    }
}

/// Full account row including server config - internal, never sent to frontend.
#[derive(Debug, Clone)]
pub struct AccountConfig {
    pub id: i64,
    pub email: String,
    pub display_name: Option<String>,
    pub provider: Provider,
    pub auth_kind: AuthKind,
    pub username: String,
    pub imap_host: String,
    pub imap_port: u16,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub imap_security: ImapSecurity,
    pub trusted_certificate: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Address {
    pub name: Option<String>,
    pub email: String,
}

/// A contact matched by search suggestions, with its interaction affinity
/// (send_count*3 + recv_count) so the UI can show how well-known it is.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContactSuggestion {
    pub name: Option<String>,
    pub email: String,
    pub interactions: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum View {
    Inbox,
    Starred,
    Snoozed,
    Sent,
    Drafts,
    /// Mail waiting to go out (#218): scheduled, sending, or failed.
    Outbox,
    /// Set aside (#212): out of the inbox, kept in reach in a tray.
    Aside,
    Done,
    Trash,
    Spam,
    All,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadSummary {
    pub id: i64,
    pub account_id: i64,
    pub account_email: String,
    pub subject: String,
    pub snippet: String,
    pub participants: Vec<Address>,
    pub last_message_at: i64,
    pub message_count: i64,
    pub unread_count: i64,
    pub is_starred: bool,
    pub has_attachments: bool,
    pub snoozed_until: Option<i64>,
    /// When "remind me if no reply" is set on mail sent in this thread.
    pub follow_up_at: Option<i64>,
    /// That reminder came due with no reply: the thread is back in the inbox.
    pub follow_up_due: bool,
    /// Which side sends the message queued in this thread.
    pub send_from: Option<SendFrom>,
    /// That message's delivery state, as [`MessageDetail::send_state`].
    pub send_state: Option<String>,
    /// Ids of labels present on any message in the thread.
    pub labels: Vec<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Label {
    pub id: i64,
    pub name: String,
    /// Hex swatch shown on chips, e.g. "#6b7280".
    pub color: String,
    /// IMAP keyword atom this label maps to on the server.
    pub keyword: String,
    pub position: i64,
    /// System auto-category (Marketing/News/Social/Pitch): classified locally
    /// at sync time, never pushed to IMAP, not deletable.
    #[serde(default)]
    pub is_auto: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentMeta {
    pub id: i64,
    pub filename: Option<String>,
    pub mime_type: Option<String>,
    pub size: Option<i64>,
    pub is_inline: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageDetail {
    pub id: i64,
    pub thread_id: i64,
    pub account_id: i64,
    pub from: Address,
    pub reply_to: Option<Vec<Address>>,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub subject: String,
    pub date: i64,
    pub is_read: bool,
    pub is_starred: bool,
    pub is_draft: bool,
    pub is_outgoing: bool,
    pub snippet: String,
    pub body_state: String,
    pub text_body: Option<String>,
    pub html_body: Option<String>,
    /// Local-only note appended by an AI automation. It is displayed after the
    /// immutable received body and is never written back to the IMAP message.
    pub automation_note: Option<String>,
    pub attachments: Vec<AttachmentMeta>,
    pub list_unsubscribe: Option<String>,
    /// Raw List-Unsubscribe-Post header; "List-Unsubscribe=One-Click" marks the
    /// HTTPS URI in `list_unsubscribe` as an RFC 8058 one-click endpoint.
    pub list_unsubscribe_post: Option<String>,
    /// Transmitting party (Sender:, Return-Path or DKIM d=) when its domain
    /// doesn't align with `from` - mailing lists, ESPs, spoofed From:.
    /// Email address or bare domain; the UI shows it as "via <domain>".
    pub via: Option<String>,
    /// A queued draft's delivery state, or "filing" while an accepted message
    /// awaits its private Sent copy on the server. "not_sent": it waited for a
    /// server this computer has left, which never got it; nothing sends it.
    /// "may_still_send": a server was told to send it, but its answer was lost
    /// before this computer stopped relying on it. It may also be sent already.
    pub send_state: Option<String>,
    /// The last delivery error when `send_state` is `"failed"`. For
    /// logs and support otherwise: what a state means is in the state.
    pub send_error: Option<String>,
    /// When a queued draft is due to go out (ms epoch), so a scheduled send
    /// can show its time. `None` for anything not waiting to send.
    #[serde(default)]
    pub send_at: Option<i64>,
    /// Which side sends a queued draft.
    #[serde(default)]
    pub send_from: Option<SendFrom>,
    /// One-time verification code found in received mail (see [`crate::otp`]).
    pub verification_code: Option<String>,
    /// For a sent message that carries an image; `None` for any other.
    pub opens: Option<Opens>,
}

/// What actually happened when the user asked to unsubscribe - the UI's toast
/// must only claim "unsubscribed" for outcomes that really completed.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum UnsubscribeOutcome {
    /// RFC 8058 one-click POST returned 2xx: the unsubscribe is done.
    OneClick,
    /// An unsubscribe request email was sent to the list's mailto: address.
    MailtoSent,
    /// No one-click endpoint (or the POST failed); the user must finish in the
    /// browser at this URL.
    #[serde(rename_all = "camelCase")]
    NeedsBrowser { url: String },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadDetail {
    pub thread: ThreadSummary,
    pub messages: Vec<MessageDetail>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadPage {
    pub threads: Vec<ThreadSummary>,
    pub next_cursor: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddPasswordAccountArgs {
    pub email: String,
    pub display_name: Option<String>,
    pub username: String,
    pub password: String,
    pub imap_host: String,
    pub imap_port: u16,
    pub smtp_host: String,
    pub smtp_port: u16,
    #[serde(default)]
    pub imap_security: ImapSecurity,
    #[serde(default)]
    pub trusted_certificate: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionTestResult {
    pub ok: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    MarkRead,
    MarkUnread,
    Star,
    Unstar,
    Archive,
    Unarchive,
    Trash,
    DeletePermanently,
    Spam,
    NotSpam,
    Move,
    Snooze,
    Unsnooze,
    AddLabel,
    RemoveLabel,
    Send,
}

impl ActionKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            ActionKind::MarkRead => "mark_read",
            ActionKind::MarkUnread => "mark_unread",
            ActionKind::Star => "star",
            ActionKind::Unstar => "unstar",
            ActionKind::Archive => "archive",
            ActionKind::Unarchive => "unarchive",
            ActionKind::Trash => "trash",
            ActionKind::DeletePermanently => "delete_permanently",
            ActionKind::Spam => "spam",
            ActionKind::NotSpam => "not_spam",
            ActionKind::Move => "move",
            ActionKind::Snooze => "snooze",
            ActionKind::Unsnooze => "unsnooze",
            ActionKind::AddLabel => "add_label",
            ActionKind::RemoveLabel => "remove_label",
            ActionKind::Send => "send",
        }
    }
    pub fn from_str(s: &str) -> Option<Self> {
        Some(match s {
            "mark_read" => ActionKind::MarkRead,
            "mark_unread" => ActionKind::MarkUnread,
            "star" => ActionKind::Star,
            "unstar" => ActionKind::Unstar,
            "archive" => ActionKind::Archive,
            "unarchive" => ActionKind::Unarchive,
            "trash" => ActionKind::Trash,
            "delete_permanently" => ActionKind::DeletePermanently,
            "spam" => ActionKind::Spam,
            "not_spam" => ActionKind::NotSpam,
            "move" => ActionKind::Move,
            "snooze" => ActionKind::Snooze,
            "unsnooze" => ActionKind::Unsnooze,
            "add_label" => ActionKind::AddLabel,
            "remove_label" => ActionKind::RemoveLabel,
            "send" => ActionKind::Send,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionParams {
    pub wake_at: Option<i64>,
    pub target_folder_id: Option<i64>,
    pub label_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PerformActionArgs {
    pub kind: ActionKind,
    pub thread_ids: Vec<i64>,
    #[serde(default)]
    pub params: Option<ActionParams>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionResult {
    pub action_ids: Vec<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftAttachmentIn {
    pub file_path: String,
    pub filename: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveDraftArgs {
    pub draft_id: Option<i64>,
    pub account_id: i64,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub bcc: Vec<Address>,
    pub subject: String,
    pub body_text: String,
    /// Rich body; goes out as text/html alongside the body_text fallback.
    #[serde(default)]
    pub body_html: Option<String>,
    pub mode: String,
    pub in_reply_to_message_id: Option<i64>,
    #[serde(default)]
    pub attachments: Vec<DraftAttachmentIn>,
    /// A send time kept on the draft without scheduling it (#218): Send
    /// schedules it then. Also kept when a scheduled email is reopened.
    #[serde(default)]
    pub planned_send_at: Option<i64>,
    /// Send + done for that planned time: archive the conversation too.
    #[serde(default)]
    pub planned_done: bool,
    /// Whether to notice when this message is opened; `Some(None)` follows the
    /// setting. Left out by devices that don't know of it, and then what the
    /// draft had stays.
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    pub track_opens: Option<Option<bool>>,
}

/// Tells a value of null (`Some(None)`) from a missing one (`None`).
fn given<'de, D: serde::Deserializer<'de>>(
    from: D,
) -> std::result::Result<Option<Option<bool>>, D::Error> {
    Option::deserialize(from).map(Some)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueSendArgs {
    pub draft_id: i64,
    pub send_at: Option<i64>,
    /// "Remind me if no reply" by this time (ms epoch).
    #[serde(default)]
    pub follow_up_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueSendResult {
    pub action_id: i64,
    pub dispatch_at: i64,
    pub send_from: SendFrom,
}

/// Which side sends a queued message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SendFrom {
    /// This engine.
    Device,
    /// The server, once it hears of it. Until then nobody does.
    Waiting,
    /// The server.
    Server,
}

impl rusqlite::types::FromSql for SendFrom {
    fn column_result(value: rusqlite::types::ValueRef<'_>) -> rusqlite::types::FromSqlResult<Self> {
        match value.as_str()? {
            "device" => Ok(SendFrom::Device),
            "waiting" => Ok(SendFrom::Waiting),
            "server" => Ok(SendFrom::Server),
            _ => Err(rusqlite::types::FromSqlError::InvalidType),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snippet {
    pub id: i64,
    pub name: String,
    pub shortcut: Option<String>,
    pub subject: Option<String>,
    pub body_text: String,
    pub usage_count: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitRuleQuery {
    /// Ownership of a dedicated label tab. Ignored when matching mail.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_tab_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub senders: Option<Vec<String>>,
    /// Never match threads from these addresses/domains, even when every
    /// positive criterion holds. Exclusions alone never make a rule match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclude_senders: Option<Vec<String>>,
    /// Match a recipient (To or Cc) address/domain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipients: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject_contains: Option<Vec<String>>,
    /// Match threads carrying any of these user (non-auto) label ids. Lets an
    /// AI-applied label like "INVOICE" route mail into a tab even when the
    /// subject holds no keyword.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels: Option<Vec<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_automated: Option<bool>,
    /// Match threads that have (true) or lack (false) an attachment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_attachment: Option<bool>,
}

/// How a text condition compares its value. Both sides are lowercased (and
/// accent-folded for subjects) before comparing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TextOp {
    Contains,
    Equals,
    StartsWith,
    /// Typically a domain: `endsWith "@github.com"`.
    EndsWith,
}

/// A split rule condition: a typed boolean tree over thread facts. Evaluated
/// in memory by [`crate::route::decide`]. Serialized with a `kind` tag, e.g.
/// `{"kind":"any","of":[{"kind":"sender","op":"endsWith","value":"@github.com"}]}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RuleCondition {
    All {
        of: Vec<RuleCondition>,
    },
    Any {
        of: Vec<RuleCondition>,
    },
    Not {
        cond: Box<RuleCondition>,
    },
    /// Any message's From address.
    Sender {
        op: TextOp,
        value: String,
    },
    /// Any message's To/Cc address (`contains` also sees display names).
    Recipient {
        op: TextOp,
        value: String,
    },
    /// Any inbound message's subject, including a local AI subject prefix.
    Subject {
        op: TextOp,
        value: String,
    },
    /// Any message in the thread carries this label.
    Label {
        id: i64,
    },
    /// The newest inbound message is (or isn't) automated.
    IsAutomated {
        value: bool,
    },
    HasAttachment {
        value: bool,
    },
}

/// Limits enforced on save so a condition stays cheap to evaluate and editable.
pub const RULE_MAX_DEPTH: usize = 8;
pub const RULE_MAX_NODES: usize = 64;

/// Why a condition was rejected on save.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RuleConditionError {
    TooDeep,
    TooLarge,
    EmptyValue,
    EmptyGroup,
    UnknownLabel {
        id: i64,
    },
    /// No positive criterion: it would match nothing (or, if allowed, everything).
    NotMatchable,
}

impl std::fmt::Display for RuleConditionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooDeep => write!(f, "condition is nested more than {RULE_MAX_DEPTH} levels"),
            Self::TooLarge => write!(f, "condition has more than {RULE_MAX_NODES} parts"),
            Self::EmptyValue => write!(f, "a condition has an empty value"),
            Self::EmptyGroup => write!(f, "a condition group is empty"),
            Self::UnknownLabel { id } => write!(f, "label {id} does not exist"),
            Self::NotMatchable => write!(f, "condition needs at least one positive criterion"),
        }
    }
}

impl RuleCondition {
    pub fn is_leaf(&self) -> bool {
        !matches!(self, Self::All { .. } | Self::Any { .. } | Self::Not { .. })
    }

    /// A condition can only match when some leaf is reached through an even
    /// number of `Not`s. Keeps the legacy guarantees that an empty rule or an
    /// exclusion-only rule never hijacks all mail.
    pub fn is_matchable(&self) -> bool {
        fn positive(c: &RuleCondition, negated: bool) -> bool {
            match c {
                RuleCondition::All { of } | RuleCondition::Any { of } => {
                    of.iter().any(|c| positive(c, negated))
                }
                RuleCondition::Not { cond } => positive(cond, !negated),
                _ => !negated,
            }
        }
        positive(self, false)
    }

    fn depth(&self) -> usize {
        match self {
            Self::All { of } | Self::Any { of } => {
                1 + of.iter().map(Self::depth).max().unwrap_or(0)
            }
            Self::Not { cond } => 1 + cond.depth(),
            _ => 1,
        }
    }

    fn nodes(&self) -> usize {
        match self {
            Self::All { of } | Self::Any { of } => 1 + of.iter().map(Self::nodes).sum::<usize>(),
            Self::Not { cond } => 1 + cond.nodes(),
            _ => 1,
        }
    }

    /// Structural checks for the save path. `user_label_ids` are the ids a
    /// `Label` leaf may reference (non-auto labels).
    pub fn validate(&self, user_label_ids: &[i64]) -> Vec<RuleConditionError> {
        let mut errs = Vec::new();
        if self.depth() > RULE_MAX_DEPTH {
            errs.push(RuleConditionError::TooDeep);
        }
        if self.nodes() > RULE_MAX_NODES {
            errs.push(RuleConditionError::TooLarge);
        }
        fn walk(c: &RuleCondition, ids: &[i64], errs: &mut Vec<RuleConditionError>) {
            match c {
                RuleCondition::All { of } | RuleCondition::Any { of } => {
                    if of.is_empty() {
                        errs.push(RuleConditionError::EmptyGroup);
                    }
                    of.iter().for_each(|c| walk(c, ids, errs));
                }
                RuleCondition::Not { cond } => walk(cond, ids, errs),
                RuleCondition::Sender { value, .. }
                | RuleCondition::Recipient { value, .. }
                | RuleCondition::Subject { value, .. } => {
                    if value.trim().is_empty() {
                        errs.push(RuleConditionError::EmptyValue);
                    }
                }
                RuleCondition::Label { id } => {
                    if !ids.contains(id) {
                        errs.push(RuleConditionError::UnknownLabel { id: *id });
                    }
                }
                RuleCondition::IsAutomated { .. } | RuleCondition::HasAttachment { .. } => {}
            }
        }
        walk(self, user_label_ids, &mut errs);
        if !self.is_matchable() {
            errs.push(RuleConditionError::NotMatchable);
        }
        errs.dedup();
        errs
    }
}

impl From<&SplitRuleQuery> for RuleCondition {
    /// The legacy flat query as a condition tree with identical semantics:
    /// fields ANDed, list values ORed, blank values ignored, exclusions as a
    /// veto. An empty query becomes an empty `All`, which is not matchable.
    fn from(q: &SplitRuleQuery) -> Self {
        fn texts(
            vals: &Option<Vec<String>>,
            mk: fn(String) -> RuleCondition,
        ) -> Option<RuleCondition> {
            let of: Vec<RuleCondition> = vals
                .iter()
                .flatten()
                .filter(|v| !v.trim().is_empty())
                .map(|v| mk(v.clone()))
                .collect();
            (!of.is_empty()).then_some(RuleCondition::Any { of })
        }
        let mut all = Vec::new();
        if let Some(c) = texts(&q.exclude_senders, |value| RuleCondition::Sender {
            op: TextOp::Contains,
            value,
        }) {
            all.push(RuleCondition::Not { cond: Box::new(c) });
        }
        if let Some(value) = q.is_automated {
            all.push(RuleCondition::IsAutomated { value });
        }
        if let Some(c) = texts(&q.senders, |value| RuleCondition::Sender {
            op: TextOp::Contains,
            value,
        }) {
            all.push(c);
        }
        if let Some(c) = texts(&q.recipients, |value| RuleCondition::Recipient {
            op: TextOp::Contains,
            value,
        }) {
            all.push(c);
        }
        if let Some(c) = texts(&q.subject_contains, |value| RuleCondition::Subject {
            op: TextOp::Contains,
            value,
        }) {
            all.push(c);
        }
        let labels: Vec<RuleCondition> = q
            .labels
            .iter()
            .flatten()
            .filter(|id| **id > 0)
            .map(|&id| RuleCondition::Label { id })
            .collect();
        if !labels.is_empty() {
            all.push(RuleCondition::Any { of: labels });
        }
        if let Some(value) = q.has_attachment {
            all.push(RuleCondition::HasAttachment { value });
        }
        RuleCondition::All { of: all }
    }
}

/// Where a thread is routed. Serialized as the legacy route-key string
/// (`"important"`, `"other"`, `"pending"`, `"label:<id>"`, `"split:<id>"`),
/// which is also what `threads.routed_tab` stores.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RouteKey {
    Important,
    Other,
    Pending,
    Label(i64),
    Split(i64),
}

impl std::fmt::Display for RouteKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Important => f.write_str("important"),
            Self::Other => f.write_str("other"),
            Self::Pending => f.write_str("pending"),
            Self::Label(id) => write!(f, "label:{id}"),
            Self::Split(id) => write!(f, "split:{id}"),
        }
    }
}

impl std::str::FromStr for RouteKey {
    type Err = String;
    fn from_str(s: &str) -> std::result::Result<Self, String> {
        let id = |rest: &str| rest.parse::<i64>().ok().filter(|id| *id > 0);
        match s {
            "important" => Ok(Self::Important),
            "other" => Ok(Self::Other),
            "pending" => Ok(Self::Pending),
            _ => {
                if let Some(n) = s.strip_prefix("label:").and_then(id) {
                    Ok(Self::Label(n))
                } else if let Some(n) = s.strip_prefix("split:").and_then(id) {
                    Ok(Self::Split(n))
                } else {
                    Err(format!("invalid route key: {s}"))
                }
            }
        }
    }
}

impl Serialize for RouteKey {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for RouteKey {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        String::deserialize(d)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitRule {
    pub id: i64,
    pub name: String,
    pub position: i64,
    /// Legacy flat query; still honored when `condition` is unset.
    pub query: SplitRuleQuery,
    /// Typed condition tree. When set it replaces `query` entirely.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<RuleCondition>,
    /// Where matching mail is routed. `None` = the rule is its own tab
    /// (`split:<id>`); otherwise e.g. `important`, `other`, or `label:<id>` to
    /// drop matches into an existing tab.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<RouteKey>,
    /// Optional AI check: when set, a thread must also pass this yes/no
    /// question (decision model, else chat model). With no condition, the AI
    /// check alone decides. Evaluated asynchronously (the thread waits as
    /// `pending`); with no AI available it never matches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai: Option<AiCheck>,
    /// Badge counts every conversation in the tab instead of only the unread
    /// ones, so a split that is fully read still shows its size.
    #[serde(default)]
    pub count_all: bool,
    /// Optional color marker in the inbox tab bar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// A yes/no question answered by the decision model (or chat fallback).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiCheck {
    pub instruction: String,
    /// Overrides `Settings::decision_min_confidence` for this check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_confidence: Option<f64>,
}

impl SplitRule {
    /// The condition actually evaluated: the typed tree, or the legacy query
    /// converted to one.
    pub fn effective_condition(&self) -> RuleCondition {
        self.condition
            .clone()
            .unwrap_or_else(|| RuleCondition::from(&self.query))
    }

    /// The route key matching threads get.
    pub fn route_key(&self) -> RouteKey {
        self.target.unwrap_or(RouteKey::Split(self.id))
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderInfo {
    pub id: i64,
    pub account_id: i64,
    /// Raw wire name (modified UTF-7); identity for every IMAP command.
    pub imap_name: String,
    /// `imap_name` decoded for people (`&BBAEQARFBDgEMg-` -> `Архив`).
    pub display_name: String,
    /// IMAP hierarchy delimiter (e.g. "/" or "."), for nesting user folders.
    pub delimiter: Option<String>,
    pub role: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncBackgroundProgress {
    pub phase: String,
    pub done: u64,
    pub total: u64,
    pub failed: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    pub account_id: i64,
    pub state: String,
    pub foreground_phase: String,
    pub background: Option<SyncBackgroundProgress>,
}

/// Structured action parsed by AI from a natural-language palette query.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiIntent {
    /// "create_event" | "compose" | "search" | "go_to" | "none"
    pub kind: String,
    pub summary: Option<String>,
    pub location: Option<String>,
    pub starts_at: Option<i64>,
    pub ends_at: Option<i64>,
    pub all_day: Option<bool>,
    pub to: Option<Vec<String>>,
    pub subject: Option<String>,
    pub body: Option<String>,
    pub query: Option<String>,
    pub view: Option<String>,
}

/// One chronological beat of a thread: who acted, and what they did.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TimelineEntry {
    /// The person who acted ("Ana Moreau", or "You" for the account owner).
    #[serde(default)]
    pub actor: String,
    /// A terse, past-tense description of what they said or did.
    #[serde(default)]
    pub event: String,
}

/// A concrete dated item found in a thread that the user may choose to add to
/// their calendar. ISO-8601 strings preserve any timezone stated by the mail.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AiCalendarSuggestion {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub start: String,
    #[serde(default)]
    pub end: Option<String>,
    #[serde(default)]
    pub all_day: bool,
    #[serde(default)]
    pub location: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

/// A follow-up the AI proposes after drafting an email, for the user to
/// confirm with one click. Internally tagged by `kind`, so it reaches the
/// frontend as a discriminated union (`{ kind: "create_event", title, ... }`)
/// and new kinds can be added without breaking older ones.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AiDraftAction {
    /// The draft or thread pins down a meeting, call, or deadline.
    CreateEvent(AiCalendarSuggestion),
}

/// A structured, sidebar-ready read of a whole thread: how it unfolded, what
/// matters, what the user must do next, and a ready-to-send draft reply.
/// A translated email body, from `ai_translate`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiTranslation {
    pub text: String,
    /// Detected (or given) source language, BCP-47; None when unknown.
    pub source: Option<String>,
    /// "on_device" for Apple's Translation framework, otherwise the model id.
    pub engine: String,
}

/// The language a text is written in, from on-device detection.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedLanguage {
    pub code: String,
    pub confidence: f32,
}

/// (Distinct from [`ThreadSummary`], which is a thread-list *row*.)
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AiThreadSummary {
    /// Chronological beats, oldest first.
    #[serde(default)]
    pub timeline: Vec<TimelineEntry>,
    /// The essential facts and decisions, as short bullet lines.
    #[serde(default)]
    pub key_points: Vec<String>,
    /// The single next thing the user should do, or `None` if nothing is owed.
    #[serde(default)]
    pub next_action: Option<String>,
    /// A short draft reply the user could send, or `None` if no reply is needed.
    #[serde(default)]
    pub proposed_reply: Option<String>,
    /// A reliable, explicitly dated event/deadline the user may add after review.
    #[serde(default)]
    pub calendar_suggestion: Option<AiCalendarSuggestion>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiUsageDay {
    pub date: String,
    pub total_tokens: i64,
    pub requests: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiUsageStats {
    pub total_tokens: i64,
    pub total_requests: i64,
    pub today_tokens: i64,
    pub yesterday_tokens: i64,
    pub last_7_days_tokens: i64,
    pub last_30_days_tokens: i64,
    pub days: Vec<AiUsageDay>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmailActivityDay {
    pub date: String,
    pub sent: i64,
    pub received: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmailStats {
    pub total_sent: i64,
    pub total_received: i64,
    pub today_sent: i64,
    pub today_received: i64,
    pub last_7_days_sent: i64,
    pub last_7_days_received: i64,
    pub last_30_days_sent: i64,
    pub last_30_days_received: i64,
    pub days: Vec<EmailActivityDay>,
}

/// One bulk sender (mail carrying List-Unsubscribe) in one account, for the
/// Subscriptions page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubscriptionSender {
    pub account_id: i64,
    /// Lowercased From address.
    pub address: String,
    pub name: Option<String>,
    /// Emails received in the last 30 days.
    pub month_count: i64,
    pub latest_subject: Option<String>,
    pub latest_at: i64,
    /// The newest message, which the unsubscribe acts on.
    pub latest_message_id: i64,
    pub unsubscribed: Option<UnsubscribeRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnsubscribeRecord {
    pub at: i64,
    pub method: UnsubscribeMethod,
    /// Mail arrived more than 14 days (10 business days) after unsubscribing.
    pub still_sending: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum UnsubscribeMethod {
    OneClick,
    Mailto,
    /// Handed to the browser, so it may never have been finished.
    Browser,
}

impl UnsubscribeMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OneClick => "oneClick",
            Self::Mailto => "mailto",
            Self::Browser => "browser",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "oneClick" => Some(Self::OneClick),
            "mailto" => Some(Self::Mailto),
            "browser" => Some(Self::Browser),
            _ => None,
        }
    }
}

/// Exact unread badge counts for split tabs and sidebar rows.
/// Map keys are stringified ids (JSON object keys must be strings).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnreadCounts {
    pub inbox: i64,
    pub important: i64,
    pub other: i64,
    pub splits: std::collections::HashMap<String, i64>,
    pub labels: std::collections::HashMap<String, i64>,
    /// "starred" | "snoozed" | "spam" | "drafts" (drafts counts all drafts, not unread)
    pub views: std::collections::HashMap<String, i64>,
}

/// Every conversation each inbox tab holds, read or not (the "all" tab-count
/// setting). Same tab membership as `UnreadCounts`, without the unread filter.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TabTotals {
    /// Every conversation in the inbox (not snoozed), whichever tab holds it.
    pub inbox: i64,
    pub important: i64,
    pub other: i64,
    pub splits: std::collections::HashMap<String, i64>,
    pub labels: std::collections::HashMap<String, i64>,
}

/// One deterministic action attached to an AI-matched automation. `value` is
/// a route key, label id, or local annotation text depending on `kind`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiAutomationAction {
    pub kind: String,
    #[serde(default)]
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AiAutomationRule {
    pub id: String,
    pub name: String,
    /// The user's original natural-language request. `instruction` is the
    /// planner's normalized match condition used at classification time.
    #[serde(default)]
    pub source_prompt: String,
    pub instruction: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub actions: Vec<AiAutomationAction>,
    /// Deterministic condition evaluated through the rule decision API
    /// ([`crate::route::decide`]). With an empty `instruction` the rule needs
    /// no model at all; with both, both must hold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<RuleCondition>,
    /// Overrides `Settings::decision_min_confidence` for the AI check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_confidence: Option<f64>,
    /// The AI check reads the email's text (up to
    /// [`crate::route::CHECK_BODY_CHARS`]) instead of only its sender, subject
    /// and preview. New mail then waits for its body to download, and the
    /// check costs more tokens.
    #[serde(default)]
    pub read_body: bool,
}

/// What a webhook answered to a test POST from the rule editor.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WebhookTestResult {
    /// The receiver answered 2xx.
    pub ok: bool,
    /// HTTP status, or `None` when no answer came.
    pub status: Option<u16>,
    /// From sending the request to the answer.
    pub latency_ms: u64,
    /// Why no answer came: "timeout", "connect" or "network".
    pub failure: Option<String>,
    /// The transport error, without the URL.
    pub detail: Option<String>,
    /// An `Authorization: Bearer` token went with the request.
    pub sent_token: bool,
}

/// One decision model endpoint in the provider chain.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionEndpoint {
    /// "openrouter" | "openai" | "custom".
    pub provider: String,
    /// Empty uses the provider default.
    #[serde(default)]
    pub model: String,
    /// Endpoint for "custom".
    #[serde(default)]
    pub base_url: String,
    /// Wire format for "custom": "openrouter" | "openai".
    #[serde(default)]
    pub format: String,
}

/// Safe, structured interpretation of a natural-language automation request.
/// The AI proposes this shape, then the core validates every action and target
/// against the local allow-list before returning it to the UI.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct AiAutomationPlan {
    pub supported: bool,
    pub name: String,
    pub instruction: String,
    pub actions: Vec<AiAutomationAction>,
    pub summary: String,
    pub issues: Vec<String>,
}

/// How often a sent message's image was asked for. It says neither who opened
/// the message nor that anyone read it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Opens {
    /// ms since 1970. Both `None` while `count` is 0.
    pub first: Option<i64>,
    pub last: Option<i64>,
    /// Opens at least a minute apart; it stops at 1000.
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub theme: String,
    /// Accent color applied on top of the theme: a preset ("violet" | "blue" |
    /// "teal" | "green" | "amber" | "orange" | "rose" | "graphite") or a custom
    /// "#rrggbb" hex.
    #[serde(default = "default_accent_color")]
    pub accent_color: String,
    /// Interface font: "" = system stack, otherwise a Google Fonts family name.
    #[serde(default)]
    pub font_family: String,
    /// Page zoom as a percentage.
    #[serde(default = "default_zoom_percent")]
    pub zoom_percent: u16,
    /// Use brighter text when the active theme is dark.
    #[serde(default)]
    pub higher_dark_contrast: bool,
    /// UI language: "system" follows the OS locale, otherwise a code like "en".
    #[serde(default = "default_language")]
    pub language: String,
    /// First day shown in calendar week and month views: "sunday" | "monday".
    #[serde(default = "default_calendar_week_start")]
    pub calendar_week_start: String,
    /// Inbox UI: "classic" (single dense line) | "avatar" (tall rows with
    /// avatars and bundled-tab rows).
    #[serde(default = "default_inbox_ui")]
    pub inbox_ui: String,
    /// Avatar inbox UI: load sender photos from Gravatar (falls back to initials).
    #[serde(default = "default_true")]
    pub show_sender_photos: bool,
    /// Avatar inbox UI: show the other tabs as bundle rows at the top of
    /// Important.
    #[serde(default = "default_true")]
    pub show_bundles: bool,
    /// Number beside inbox tabs and bundle rows: "unread" (unread
    /// conversations) | "all" (every conversation the tab holds, hidden on
    /// the open tab) | "off".
    #[serde(default = "default_tab_counts")]
    pub tab_counts: String,
    /// Avatar inbox UI: place bundles among Important mail by their newest
    /// message and open them in place, instead of pinning them on top.
    #[serde(default)]
    pub inline_bundles: bool,
    /// Avatar inbox UI with bundles on top: hide the tab bar on Important,
    /// since the bundles already lead to every tab (#209).
    #[serde(default)]
    pub hide_tabs_with_bundles: bool,
    /// Inbox tabs hidden while they hold no mail (#211), by route key
    /// ("s3" for a split, "l7" for a label tab, "other").
    #[serde(default)]
    pub hide_empty_tabs: Vec<String>,
    pub undo_send_seconds: i64,
    /// Notice when sent messages are opened, unless a message says otherwise.
    /// Needs a server with an address for it: see `open_tracking`.
    #[serde(default)]
    pub open_tracking: bool,
    #[serde(default)]
    pub load_remote_images: bool,
    #[serde(default = "default_ai_base_url")]
    pub ai_base_url: String,
    /// OpenRouter only: route chat and decision requests to providers with
    /// zero data retention that don't collect prompts (`provider.zdr` +
    /// `provider.data_collection: "deny"`). Requests for a model with no such
    /// provider fail instead of falling back.
    #[serde(default = "default_true")]
    pub ai_zero_retention: bool,
    #[serde(default = "default_ai_model")]
    pub ai_model: String,
    /// Per-tier model ids, all sharing `ai_base_url` + the stored API key. An
    /// empty tier falls back to `ai_model`, so existing single-model setups keep
    /// working until tiers are configured.
    #[serde(default)]
    pub ai_model_instant: String,
    #[serde(default)]
    pub ai_model_cheap: String,
    #[serde(default)]
    pub ai_model_intelligent: String,
    /// Which tier each AI scenario uses: "instant" | "cheap" | "intelligent".
    #[serde(default = "default_tier_intelligent")]
    pub ai_tier_ask: String,
    #[serde(default = "default_tier_intelligent")]
    pub ai_tier_draft: String,
    #[serde(default = "default_tier_instant")]
    pub ai_tier_summarize: String,
    #[serde(default = "default_tier_cheap")]
    pub ai_tier_voice: String,
    /// OAuth app registrations supplied by the user. Env vars
    /// (COMAIL_GOOGLE_CLIENT_ID etc.) override these when set.
    #[serde(default)]
    pub google_client_id: String,
    #[serde(default)]
    pub google_client_secret: String,
    #[serde(default)]
    pub ms_client_id: String,
    /// Only for Web-type Entra registrations; public (desktop) clients must
    /// leave this empty or Microsoft rejects the token request.
    #[serde(default)]
    pub ms_client_secret: String,
    /// The person's own Zoom app, used to create Zoom meetings.
    #[serde(default)]
    pub zoom_client_id: String,
    /// Semantic-search embedding backend: "local" | "off". Local runs a small
    /// model on-device; off disables vector indexing (keyword search only).
    #[serde(default = "default_embedding_backend")]
    pub embedding_backend: String,
    /// Registry key of the local embedding model (see `embed::registry`).
    #[serde(default = "default_embedding_model")]
    pub embedding_model: String,
    /// Suggest AI quick replies when a reply composer opens. Each suggestion
    /// request sends the thread to the chat model; off makes no request.
    #[serde(default = "default_true")]
    pub ai_quick_replies: bool,
    /// When true, AI drafts are written in the user's learned voice.
    #[serde(default)]
    pub voice_drafting: bool,
    /// Distilled style profile learned from the user's sent mail (plain text).
    #[serde(default)]
    pub voice_profile: String,
    /// When the voice profile was last learned (ms epoch; 0 = never).
    #[serde(default)]
    pub voice_learned_at: i64,
    /// Minutes before a meeting to fire a desktop reminder; 0 disables.
    #[serde(default = "default_notify_lead")]
    pub meeting_notify_lead_minutes: i64,
    /// Desktop notification on new mail.
    #[serde(default = "default_true")]
    pub notifications_enabled: bool,
    /// Show the opening of the message body in new-mail notifications. Off by
    /// default: banners can be seen by anyone near the screen. Spam never
    /// shows an excerpt.
    #[serde(default)]
    pub notification_body_excerpt: bool,
    /// Play a sound when new mail arrives.
    #[serde(default = "default_true")]
    pub sound_enabled: bool,
    /// Play a sound when sending. Blobs saved before this existed inherit
    /// `sound_enabled`, which used to cover both (see `repo::settings::get`).
    #[serde(default = "default_true")]
    pub send_sound_enabled: bool,
    /// Copy verification codes from newly arrived mail to the clipboard
    /// (Universal Clipboard then offers them on the user's other devices).
    #[serde(default = "default_true")]
    pub copy_verification_codes: bool,
    /// After archiving from a conversation, open the next thread (vs. back to list).
    #[serde(default = "default_true")]
    pub auto_advance: bool,
    /// Archiving or trashing a thread also marks its unread mail read.
    #[serde(default)]
    pub archive_marks_read: bool,
    /// After sending a reply, leave the conversation (open the next one or
    /// go back to the list, following `auto_advance`) instead of staying on it.
    #[serde(default)]
    pub leave_after_reply: bool,
    /// After selecting a thread with `x`, move the cursor to the next row. Off
    /// makes `x` toggle in place (Gmail-style), leaving the cursor put.
    #[serde(default = "default_true")]
    pub select_advance: bool,
    /// Opening a conversation shows every message expanded, instead of only
    /// the unread ones and the latest.
    #[serde(default)]
    pub expand_all_messages: bool,
    /// Open new messages and replies in their own window instead of inside
    /// the main window.
    #[serde(default)]
    pub compose_in_window: bool,
    /// Action shortcuts act on the list row under the mouse (when nothing is
    /// selected), not only on the keyboard cursor's row.
    #[serde(default = "default_true")]
    pub hover_actions: bool,
    /// Esc on another inbox tab (with nothing else open) returns to Important.
    #[serde(default = "default_true")]
    pub esc_to_primary_tab: bool,
    /// Press on a list row and drag to select a range of conversations.
    #[serde(default = "default_true")]
    pub drag_select: bool,
    /// After an unsubscribe, offer to archive that sender's older inbox mail.
    #[serde(default = "default_true")]
    pub unsubscribe_archive_offer: bool,
    /// Automatic Marketing/News/Social/Pitch categorization at sync time.
    #[serde(default = "default_true")]
    pub auto_labels_enabled: bool,
    /// Show synced Gmail labels instead of Comail category tabs in Gmail inboxes.
    #[serde(default)]
    pub show_gmail_label_tabs: bool,
    /// When true, mail that no routing rule catches is sorted into a category by
    /// the AI classifier (using `ai_category_prompt`) instead of the built-in
    /// heuristic. Off, or with no API key, falls back to the heuristic.
    #[serde(default)]
    pub ai_categorize: bool,
    /// Natural-language description of the categories, fed to the AI classifier.
    /// Empty uses a built-in default prompt.
    #[serde(default)]
    pub ai_category_prompt: String,
    /// Compound workflows matched by the AI. The model only returns rule ids;
    /// every mailbox mutation comes from this explicit, user-owned allow-list.
    #[serde(default)]
    pub ai_automation_rules: Vec<AiAutomationRule>,
    /// Decision model used for categories and rule questions: "off" |
    /// "openrouter" (TypeSafe Jev and other OpenRouter decision models) |
    /// "openai" (OpenAI Decisions API) | "custom". Off, or a failing provider,
    /// falls back to the chat classifier, then the heuristic.
    #[serde(default = "default_decision_provider")]
    pub decision_provider: String,
    /// Endpoint for the "custom" provider.
    #[serde(default)]
    pub decision_base_url: String,
    /// Wire format for the "custom" provider: "openrouter" | "openai".
    #[serde(default = "default_decision_provider_format")]
    pub decision_format: String,
    /// Decision model id; empty uses the provider default.
    #[serde(default)]
    pub decision_model: String,
    /// Answers less certain than this (0..1) count as "no".
    #[serde(default = "default_decision_min_confidence")]
    pub decision_min_confidence: f64,
    /// Backup decision providers, tried in order when the primary fails.
    #[serde(default)]
    pub decision_backups: Vec<DecisionEndpoint>,
    /// Where decision models are used. Off = that feature asks the chat model.
    #[serde(default = "default_true")]
    pub decision_use_categories: bool,
    #[serde(default = "default_true")]
    pub decision_use_rules: bool,
    #[serde(default = "default_true")]
    pub decision_use_splits: bool,
    /// When every decision provider fails (or none is set), ask the chat
    /// model (API, local, or Apple on-device). Off = only decision models.
    #[serde(default = "default_true")]
    pub decision_chat_fallback: bool,
    /// Guidance per AI category, keyed by the category label's keyword. Empty
    /// uses the built-in description (built-ins) or the name alone (custom).
    #[serde(default)]
    pub ai_category_descriptions: std::collections::HashMap<String, String>,
    /// Serve the local MCP endpoint so AI clients can use the mailbox.
    #[serde(default)]
    pub mcp_enabled: bool,
    /// Loopback port for the MCP endpoint.
    #[serde(default = "default_mcp_port")]
    pub mcp_port: u16,
    /// MCP clients may create, edit and delete drafts (never sends).
    #[serde(default = "default_true")]
    pub mcp_allow_drafts: bool,
    /// MCP clients may send drafts (still subject to the undo-send delay).
    #[serde(default)]
    pub mcp_allow_send: bool,
    /// MCP clients may archive, trash, label, move and flag threads.
    #[serde(default)]
    pub mcp_allow_actions: bool,
    /// MCP clients may irreversibly delete messages already in Trash. Requires
    /// `mcp_allow_actions` as well.
    #[serde(default)]
    pub mcp_allow_permanent_delete: bool,
    /// MCP clients may change comail's own setup: settings, labels, inbox
    /// tabs, snippets and automation rules. Never their own MCP permissions,
    /// keys or OAuth secrets.
    #[serde(default)]
    pub mcp_allow_settings: bool,
    /// MCP clients may create, edit, delete and answer calendar events.
    #[serde(default)]
    pub mcp_allow_calendar: bool,
    /// The user's own rules, appended to what MCP clients are told about comail.
    #[serde(default)]
    pub mcp_instructions: String,
    /// Which model tier the AI classifier uses: "instant" | "cheap" | "intelligent".
    #[serde(default = "default_tier_instant")]
    pub ai_tier_categorize: String,
    /// How email is translated: "llm" (the configured AI model, default) or
    /// "on_device" (Apple's Translation framework, falling back to the AI
    /// model when a language pair isn't downloaded).
    #[serde(default = "default_translate_engine")]
    pub translate_engine: String,
    /// Which model tier translation uses on the AI model.
    #[serde(default = "default_tier_intelligent")]
    pub ai_tier_translate: String,
    /// Language to translate into (BCP-47, e.g. "en"); "" follows the app language.
    #[serde(default)]
    pub translate_target: String,
    /// Offer "Translate" on mail written in another language.
    #[serde(default = "default_true")]
    pub translate_offer: bool,
    /// Languages never offered for translation (base BCP-47 codes, e.g. "vi").
    #[serde(default)]
    pub translate_never: Vec<String>,
    /// Group the thread list under date headers (Today / Yesterday / …).
    #[serde(default = "default_true")]
    pub group_by_date: bool,
    /// When true, compose "To" autocomplete suggests contacts from every account;
    /// off (default) scopes suggestions to the account you're sending from.
    #[serde(default)]
    pub contact_suggest_all_accounts: bool,
    /// Show the unread count on the app icon (macOS Dock badge).
    #[serde(default = "default_true")]
    pub dock_badge_enabled: bool,
    /// Which count the badge shows: "inbox" (all unread) | "important".
    #[serde(default = "default_badge_source")]
    pub dock_badge_source: String,
    /// Show the unread count on the tray icon (drawn on Windows and Linux)
    /// and in its tooltip. Counts what `dock_badge_source` picks.
    #[serde(default = "default_true")]
    pub tray_badge_enabled: bool,
    /// Which incoming mail raises a desktop notification: "important" (mail that
    /// lands in the Important tab, the default and historical behavior), "all"
    /// (every incoming inbox message), or "tabs" (only the tabs named in
    /// `notification_tabs`). The master `notifications_enabled` toggle gates all
    /// three.
    #[serde(default = "default_notification_scope")]
    pub notification_scope: String,
    /// Route keys whose mail notifies when `notification_scope` is "tabs":
    /// "important", "other", "split:<id>", or "label:<id>" (the same keys stored
    /// in `threads.routed_tab`).
    #[serde(default)]
    pub notification_tabs: Vec<String>,
    /// Legacy plain-text signature map, keyed by stringified account id.
    /// Superseded by `signature_list`/`signature_defaults`; retained only so old
    /// blobs deserialize and are folded in by `migrate_signatures`.
    #[serde(default)]
    pub signatures: std::collections::HashMap<String, String>,
    /// Rich signatures. An account may own several; the composer picks one by
    /// mode via `signature_defaults` (or a manual override).
    #[serde(default)]
    pub signature_list: Vec<Signature>,
    /// Which signature each account defaults to, keyed by stringified account id.
    #[serde(default)]
    pub signature_defaults: std::collections::HashMap<String, SignatureDefaults>,
    /// Per-account theme override ("snow" | "carbon" | "system"), keyed by
    /// stringified account id. Missing = follow the global `theme`.
    #[serde(default)]
    pub account_themes: std::collections::HashMap<String, String>,
    /// Show which account each unified-inbox row belongs to (dot + short name).
    #[serde(default = "default_true")]
    pub show_account_badges: bool,
    /// How the BETA list marks a row's account (#198): "label" (dot and short
    /// name), "ring" (a colored ring around the sender's picture) or
    /// "stripe" (a thin bar along the row's left edge).
    #[serde(default = "default_account_marker")]
    pub account_marker: String,
    /// Region format for dates and times (#217), a BCP 47 tag like "de-DE";
    /// empty follows the interface language.
    #[serde(default)]
    pub date_region: String,
    /// "auto" (the region's clock), "h12" or "h23".
    #[serde(default = "default_hour_cycle")]
    pub hour_cycle: String,
    /// When comail starts at sign-in, keep the window hidden (tray / Dock)
    /// instead of opening it. Whether it starts at sign-in at all is an OS
    /// login item, not a setting.
    #[serde(default)]
    pub start_minimized: bool,
    /// Show the first line of message text beside the subject in mail lists.
    #[serde(default = "default_true")]
    pub show_message_previews: bool,
    /// Per-account marker color (hex), keyed by stringified account id.
    /// Missing = the frontend derives a stable hue from the address.
    #[serde(default)]
    pub account_colors: std::collections::HashMap<String, String>,
    /// Short name shown on inbox rows, keyed by stringified account id.
    /// Missing = display name, else the address local part.
    #[serde(default)]
    pub account_short_names: std::collections::HashMap<String, String>,
    /// Rebound keyboard shortcuts: command id -> its full key list in the
    /// frontend registry's form ("e", "shift+e", "mod+enter", "g i"); an
    /// empty list unbinds the command. Missing ids keep their default keys.
    #[serde(default)]
    pub keyboard_shortcuts: std::collections::HashMap<String, Vec<String>>,
}

/// A named, rich-HTML signature belonging to one account.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Signature {
    pub id: String,
    pub account_id: i64,
    pub name: String,
    /// Rich body (sanitized HTML; same markup the composer emits).
    pub html: String,
}

/// Per-account default signature choice, Gmail-style: one for new mail, one for
/// replies/forwards. `None` means "no signature".
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignatureDefaults {
    #[serde(default)]
    pub new_id: Option<String>,
    #[serde(default)]
    pub reply_id: Option<String>,
}

impl Settings {
    /// The retired "holiday" theme reads back as Snow (it was a light theme),
    /// both globally and as a per-account override.
    pub fn migrate_themes(&mut self) {
        if self.theme == "holiday" {
            self.theme = "snow".into();
        }
        for theme in self.account_themes.values_mut() {
            if theme == "holiday" {
                *theme = "snow".into();
            }
        }
    }

    /// Fold a legacy plain-text `signatures` map into the rich `signature_list`
    /// on first read: one named signature per account, set as both the new-mail
    /// and reply default. Idempotent - only runs while `signature_list` is empty
    /// and legacy entries exist; clears `signatures` once folded so it never runs
    /// twice.
    pub fn migrate_signatures(&mut self) {
        if !self.signature_list.is_empty() || self.signatures.is_empty() {
            self.signatures.clear();
            return;
        }
        // Deterministic order so ids/tests are stable across runs.
        let mut entries: Vec<(String, String)> = self.signatures.drain().collect();
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        for (acc_key, text) in entries {
            if text.trim().is_empty() {
                continue;
            }
            let account_id: i64 = acc_key.parse().unwrap_or(0);
            let id = format!("sig-{acc_key}");
            self.signature_list.push(Signature {
                id: id.clone(),
                account_id,
                name: "Signature".into(),
                html: text_to_html(&text),
            });
            self.signature_defaults.insert(
                acc_key,
                SignatureDefaults {
                    new_id: Some(id.clone()),
                    reply_id: Some(id),
                },
            );
        }
    }
}

/// Plain text -> minimal HTML: escape, newlines to `<br>`. Mirrors the frontend
/// `textToHtml` (src/lib/richtext.ts) so migrated signatures render identically.
fn text_to_html(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\n', "<br>")
}

fn default_true() -> bool {
    true
}

fn default_notify_lead() -> i64 {
    10
}

fn default_embedding_backend() -> String {
    "local".into()
}
fn default_embedding_model() -> String {
    crate::embed::DEFAULT_MODEL.into()
}
fn default_language() -> String {
    "system".into()
}
fn default_calendar_week_start() -> String {
    "monday".into()
}
fn default_accent_color() -> String {
    "violet".into()
}
fn default_inbox_ui() -> String {
    "classic".into()
}
fn default_tab_counts() -> String {
    "unread".into()
}
fn default_account_marker() -> String {
    "label".into()
}
fn default_hour_cycle() -> String {
    "auto".into()
}
fn default_ai_base_url() -> String {
    crate::ai::DEFAULT_BASE_URL.into()
}
fn default_ai_model() -> String {
    crate::ai::DEFAULT_MODEL.into()
}

fn default_decision_provider() -> String {
    "off".into()
}

fn default_decision_provider_format() -> String {
    "openrouter".into()
}

fn default_decision_min_confidence() -> f64 {
    0.6
}
fn default_tier_intelligent() -> String {
    "intelligent".into()
}
fn default_translate_engine() -> String {
    "llm".into()
}
fn default_tier_instant() -> String {
    "instant".into()
}
fn default_tier_cheap() -> String {
    "cheap".into()
}
fn default_mcp_port() -> u16 {
    crate::mcp::DEFAULT_PORT
}
fn default_badge_source() -> String {
    "inbox".into()
}
fn default_notification_scope() -> String {
    "important".into()
}

fn default_zoom_percent() -> u16 {
    100
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: "system".into(),
            accent_color: default_accent_color(),
            font_family: String::new(),
            zoom_percent: default_zoom_percent(),
            higher_dark_contrast: false,
            language: "system".into(),
            calendar_week_start: default_calendar_week_start(),
            inbox_ui: default_inbox_ui(),
            show_sender_photos: true,
            show_bundles: true,
            tab_counts: default_tab_counts(),
            inline_bundles: false,
            hide_tabs_with_bundles: false,
            hide_empty_tabs: Vec::new(),
            undo_send_seconds: 3,
            open_tracking: false,
            load_remote_images: false,
            ai_base_url: default_ai_base_url(),
            ai_zero_retention: true,
            ai_model: default_ai_model(),
            ai_model_instant: String::new(),
            ai_model_cheap: String::new(),
            ai_model_intelligent: String::new(),
            ai_tier_ask: default_tier_intelligent(),
            ai_tier_draft: default_tier_intelligent(),
            ai_tier_summarize: default_tier_instant(),
            ai_tier_voice: default_tier_cheap(),
            google_client_id: String::new(),
            google_client_secret: String::new(),
            ms_client_id: String::new(),
            ms_client_secret: String::new(),
            zoom_client_id: String::new(),
            embedding_backend: default_embedding_backend(),
            embedding_model: default_embedding_model(),
            ai_quick_replies: true,
            voice_drafting: false,
            voice_profile: String::new(),
            voice_learned_at: 0,
            meeting_notify_lead_minutes: 10,
            notifications_enabled: true,
            notification_body_excerpt: false,
            sound_enabled: true,
            send_sound_enabled: true,
            copy_verification_codes: true,
            auto_advance: true,
            archive_marks_read: false,
            leave_after_reply: false,
            select_advance: true,
            expand_all_messages: false,
            compose_in_window: false,
            hover_actions: true,
            esc_to_primary_tab: true,
            drag_select: true,
            unsubscribe_archive_offer: true,
            auto_labels_enabled: true,
            show_gmail_label_tabs: false,
            ai_categorize: false,
            ai_category_prompt: String::new(),
            ai_automation_rules: Vec::new(),
            decision_provider: default_decision_provider(),
            decision_base_url: String::new(),
            decision_format: default_decision_provider_format(),
            decision_model: String::new(),
            decision_min_confidence: default_decision_min_confidence(),
            decision_backups: Vec::new(),
            decision_use_categories: true,
            decision_use_rules: true,
            decision_use_splits: true,
            decision_chat_fallback: true,
            ai_category_descriptions: Default::default(),
            mcp_enabled: false,
            mcp_port: default_mcp_port(),
            mcp_allow_drafts: true,
            mcp_allow_send: false,
            mcp_allow_actions: false,
            mcp_allow_permanent_delete: false,
            mcp_allow_settings: false,
            mcp_allow_calendar: false,
            mcp_instructions: String::new(),
            ai_tier_categorize: default_tier_instant(),
            translate_engine: default_translate_engine(),
            ai_tier_translate: default_tier_intelligent(),
            translate_target: String::new(),
            translate_offer: true,
            translate_never: Vec::new(),
            group_by_date: true,
            contact_suggest_all_accounts: false,
            dock_badge_enabled: true,
            dock_badge_source: default_badge_source(),
            tray_badge_enabled: true,
            notification_scope: default_notification_scope(),
            notification_tabs: Vec::new(),
            signatures: std::collections::HashMap::new(),
            signature_list: Vec::new(),
            signature_defaults: std::collections::HashMap::new(),
            account_themes: std::collections::HashMap::new(),
            show_account_badges: true,
            account_marker: default_account_marker(),
            date_region: String::new(),
            hour_cycle: default_hour_cycle(),
            start_minimized: false,
            show_message_previews: true,
            account_colors: std::collections::HashMap::new(),
            account_short_names: std::collections::HashMap::new(),
            keyboard_shortcuts: std::collections::HashMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddingStatus {
    /// Whether the local embedding backend is enabled.
    pub enabled: bool,
    /// Active model registry key.
    pub model: String,
    /// Messages with a cached body (embedding candidates).
    pub total: i64,
    /// Messages embedded for the active model.
    pub embedded: i64,
    /// Messages queued for embedding.
    pub pending: i64,
    /// Whether the model is loaded and the index is serving.
    pub ready: bool,
    /// Whether the active model's files are on this computer (bundled and
    /// copied, or downloaded before). When not, first use downloads them.
    pub model_on_disk: bool,
    /// Whether the model is being downloaded right now.
    pub downloading: bool,
    /// Bytes received so far while `downloading`.
    pub download_bytes: u64,
    /// Expected size of the download in bytes; 0 while unknown.
    pub download_total: u64,
}

/// One email the assistant numbered for citations (`[n]`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AskCitation {
    pub message_id: i64,
    pub thread_id: i64,
    pub subject: String,
    pub from: String,
    pub date: i64,
    pub snippet: String,
}

/// The newest one-time code found in recently received mail.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VerificationCode {
    pub code: String,
    pub message_id: i64,
    pub thread_id: i64,
    /// Sender display name, or address when there's no name.
    pub sender: String,
    pub subject: String,
    pub received_at: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiStatus {
    pub configured: bool,
    pub model: String,
    pub base_url: String,
    /// Apple Intelligence (on-device model) availability on this Mac:
    /// "available", "deviceNotEligible", "notEnabled", "modelNotReady",
    /// "osTooOld" or "unsupported" (not macOS / built without the SDK).
    pub apple_intelligence: String,
    /// A decision provider is selected and has a key.
    #[serde(default)]
    pub decision_configured: bool,
    /// The decision model in use ("" when off).
    #[serde(default)]
    pub decision_model: String,
}

/// Outcome of a Settings "Test" against the decision provider.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionTestResult {
    pub provider: String,
    pub model: String,
    pub ok: bool,
    pub latency_ms: i64,
    /// The model's probability that the sample invoice is an invoice.
    pub probability: f64,
    /// Why the provider failed ("" when ok).
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarEvent {
    pub id: i64,
    pub account_id: i64,
    pub message_id: Option<i64>,
    pub summary: Option<String>,
    pub location: Option<String>,
    pub organizer: Option<String>,
    pub description: Option<String>,
    pub attendees: Vec<EventAttendee>,
    pub join_url: Option<String>,
    /// Our response to the invite: ACCEPTED | TENTATIVE | DECLINED.
    pub rsvp_status: Option<String>,
    /// Created in Comail (vs. parsed from an incoming invite).
    pub is_local: bool,
    /// CalDAV collection this event syncs with; None = local-only.
    pub calendar_id: Option<i64>,
    /// Raw RRULE when the event repeats (UI badges "repeats").
    pub rrule: Option<String>,
    /// Master dates for an expanded occurrence. Edits operate on the series.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub series_starts_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub series_ends_at: Option<i64>,
    pub starts_at: i64,
    pub ends_at: Option<i64>,
    pub all_day: bool,
    pub status: Option<String>,
    pub method: Option<String>,
    /// Service that hosts the meeting: "teams" | "zoom". None for no online
    /// meeting, or a link that was only typed or pasted.
    #[serde(default)]
    pub meeting_provider: Option<String>,
    /// The meeting's link is still to come, from Outlook or the server.
    #[serde(default)]
    pub meeting_pending: bool,
    /// Why the change is saved here but not (fully) in the calendar or meeting
    /// service. Only on the result of a change, never stored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync_error: Option<String>,
}

/// A discovered CalDAV calendar collection.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Calendar {
    pub id: i64,
    pub account_id: i64,
    pub url: String,
    pub display_name: Option<String>,
    pub color: Option<String>,
    pub read_only: bool,
    pub enabled: bool,
    pub is_default: bool,
    pub last_synced_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventAttendee {
    pub email: String,
    pub name: Option<String>,
    /// NEEDS-ACTION | ACCEPTED | TENTATIVE | DECLINED
    pub partstat: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateEventArgs {
    pub account_id: i64,
    /// Target calendar collection; None = account's default (or local-only).
    #[serde(default)]
    pub calendar_id: Option<i64>,
    pub summary: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub location: Option<String>,
    #[serde(default)]
    pub join_url: Option<String>,
    pub starts_at: i64,
    pub ends_at: i64,
    #[serde(default)]
    pub all_day: bool,
    /// Invites are emailed (ICS METHOD:REQUEST) to every attendee.
    #[serde(default)]
    pub attendees: Vec<Address>,
    /// Create a real meeting with the event: "teams" (needs a Microsoft
    /// account) or "zoom". Replaces `join_url`.
    #[serde(default)]
    pub online_meeting: Option<String>,
}

/// Whether Zoom meetings can be created.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ZoomStatus {
    /// The official app is available for a one-click connection.
    pub built_in: bool,
    /// Some Zoom app is set up: the person's own, or the official one.
    pub configured: bool,
    pub connected: bool,
    /// The redirect address to enter in the Zoom app.
    pub redirect_uri: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RsvpEventArgs {
    pub event_id: i64,
    /// accepted | tentative | declined
    pub response: String,
}

/// The values the user saw when opening an editor or starting a drag.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CalendarEditSnapshot {
    pub summary: Option<String>,
    pub description: Option<String>,
    pub location: Option<String>,
    pub join_url: Option<String>,
    pub starts_at: i64,
    pub ends_at: Option<i64>,
    pub all_day: bool,
    /// Responses are owned by guests and merge independently from organizer edits.
    pub attendees: Vec<Address>,
}

impl From<&CalendarEvent> for CalendarEditSnapshot {
    fn from(event: &CalendarEvent) -> Self {
        Self {
            summary: event.summary.clone(),
            description: event.description.clone(),
            location: event.location.clone(),
            join_url: event.join_url.clone(),
            starts_at: event.starts_at,
            ends_at: event.ends_at,
            all_day: event.all_day,
            attendees: event
                .attendees
                .iter()
                .map(|guest| Address {
                    email: guest.email.clone(),
                    name: guest.name.clone(),
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateEventArgs {
    pub event_id: i64,
    #[serde(default)]
    pub expected: Option<CalendarEditSnapshot>,
    pub summary: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub location: Option<String>,
    #[serde(default)]
    pub join_url: Option<String>,
    pub starts_at: i64,
    pub ends_at: i64,
    #[serde(default)]
    pub all_day: bool,
    #[serde(default)]
    pub attendees: Vec<Address>,
    /// Email an updated REQUEST ICS to attendees (organizer only).
    #[serde(default = "default_true")]
    pub notify: bool,
    /// "teams" | "zoom" adds that meeting, "none" takes a Zoom meeting away,
    /// None leaves whatever the event has.
    #[serde(default)]
    pub online_meeting: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectCalendarArgs {
    pub account_id: i64,
    /// "google" | "generic"
    pub kind: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub password: Option<String>,
}

// ---------- CardDAV contacts (read-only) ----------

/// Connect a CardDAV server to a mail account. Credentials are either typed
/// (`username` + `password`) or reused from the generic CalDAV login of
/// `reuse_calendar_account_id`, which must point at the same server.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectContactsArgs {
    pub account_id: i64,
    pub url: String,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub reuse_calendar_account_id: Option<i64>,
}

/// A discovered CardDAV address book.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddressBook {
    pub id: i64,
    pub account_id: i64,
    pub url: String,
    pub display_name: Option<String>,
    pub enabled: bool,
    pub card_count: i64,
    pub last_synced_at: Option<i64>,
}

/// A mail account's CardDAV connection and its address books.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactServer {
    pub account_id: i64,
    pub base_url: String,
    pub username: Option<String>,
    /// Last sync cycle's error ("needs_reauth" for a rejected login); None
    /// when it succeeded.
    pub last_error: Option<String>,
    /// End of the last sync cycle that finished without errors.
    pub last_synced_at: Option<i64>,
    pub address_books: Vec<AddressBook>,
}

/// A generic CalDAV login whose credentials a CardDAV connection on the same
/// server can reuse. Never carries the password.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarLogin {
    pub account_id: i64,
    pub username: String,
    /// Origin of the configured calendar server.
    pub origin: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardEmail {
    pub email: String,
    pub kind: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CardPhone {
    pub number: String,
    pub kind: Option<String>,
}

/// Address-book details for one email address, for the contact pane.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactCard {
    pub name: Option<String>,
    pub nickname: Option<String>,
    pub org: Option<String>,
    pub title: Option<String>,
    pub emails: Vec<CardEmail>,
    pub phones: Vec<CardPhone>,
    pub address_book: Option<String>,
}

/// Standard IMAP folder roles.
pub mod roles {
    pub const INBOX: &str = "inbox";
    pub const ARCHIVE: &str = "archive";
    pub const SENT: &str = "sent";
    pub const DRAFTS: &str = "drafts";
    pub const TRASH: &str = "trash";
    pub const SPAM: &str = "spam";
    pub const ALL: &str = "all";
    pub const SNOOZED: &str = "snoozed";
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_account_requests_keep_tls_and_reject_unencrypted_security_modes() {
        let mut args = serde_json::json!({
            "email": "test@example.test", "username": "test", "password": "test-password",
            "imapHost": "imap.example.test", "imapPort": 993,
            "smtpHost": "smtp.example.test", "smtpPort": 587,
        });
        let old: AddPasswordAccountArgs = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(old.imap_security, ImapSecurity::Tls);
        assert!(old.trusted_certificate.is_none());
        args["imapSecurity"] = "none".into();
        assert!(serde_json::from_value::<AddPasswordAccountArgs>(args).is_err());
    }

    #[test]
    fn action_kind_string_roundtrip() {
        let kinds = [
            ActionKind::MarkRead,
            ActionKind::MarkUnread,
            ActionKind::Star,
            ActionKind::Unstar,
            ActionKind::Archive,
            ActionKind::Unarchive,
            ActionKind::Trash,
            ActionKind::Spam,
            ActionKind::NotSpam,
            ActionKind::Move,
            ActionKind::Snooze,
            ActionKind::Unsnooze,
            ActionKind::AddLabel,
            ActionKind::RemoveLabel,
        ];
        for k in kinds {
            assert_eq!(ActionKind::from_str(k.as_str()), Some(k), "roundtrip {k:?}");
        }
        assert_eq!(ActionKind::from_str("bogus"), None);
    }

    #[test]
    fn provider_string_roundtrip() {
        for p in [Provider::Imap, Provider::Gmail, Provider::Microsoft] {
            assert_eq!(Provider::from_str(p.as_str()), p);
        }
    }

    #[test]
    fn settings_serde_defaults_for_new_fields() {
        let s: Settings = serde_json::from_str(
            r#"{"theme":"snow","undoSendSeconds":5,"loadRemoteImages":false}"#,
        )
        .unwrap();
        assert!(s.notifications_enabled);
        assert!(s.auto_advance);
        assert!(s.auto_labels_enabled);
        assert!(!s.show_gmail_label_tabs);
        assert!(s.signatures.is_empty());
        assert_eq!(s.ai_base_url, crate::ai::DEFAULT_BASE_URL);
        assert!(s.ai_zero_retention);
        assert!(s.ai_quick_replies);
        assert!(s.keyboard_shortcuts.is_empty());
    }

    #[test]
    fn settings_keyboard_shortcuts_roundtrip() {
        let s: Settings = serde_json::from_str(
            r#"{"theme":"snow","undoSendSeconds":5,"loadRemoteImages":false,
                "keyboardShortcuts":{"mark-done":["y","g e"],"compose":[]}}"#,
        )
        .unwrap();
        assert_eq!(s.keyboard_shortcuts["mark-done"], vec!["y", "g e"]);
        assert!(s.keyboard_shortcuts["compose"].is_empty());
        let json = serde_json::to_value(&s).unwrap();
        assert_eq!(json["keyboardShortcuts"]["mark-done"][1], "g e");
        assert_eq!(json["keyboardShortcuts"]["compose"], serde_json::json!([]));
    }
}
