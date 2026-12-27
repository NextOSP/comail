//! Argument and reply shapes that exist only between a host and its interface.

use comail_core::models::{AiCheck, RouteKey, RuleCondition, SplitRuleQuery};
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchArgs {
    pub query: String,
    pub account_id: Option<i64>,
    pub limit: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnippetInput {
    pub id: Option<i64>,
    pub name: String,
    pub shortcut: Option<String>,
    pub subject: Option<String>,
    pub body_text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitInput {
    pub id: Option<i64>,
    pub name: String,
    pub position: i64,
    #[serde(default)]
    pub query: SplitRuleQuery,
    /// Typed condition tree; replaces `query` when present.
    #[serde(default)]
    pub condition: Option<RuleCondition>,
    /// Route key matching mail is sent to, or `None` for a self-tab split.
    #[serde(default)]
    pub target: Option<RouteKey>,
    /// Optional AI check answered by the decision model.
    #[serde(default)]
    pub ai: Option<AiCheck>,
    /// Badge every conversation in the tab, not just the unread ones.
    #[serde(default)]
    pub count_all: bool,
}

/// One reorderable tab: `kind` is `"split"` or `"label"`, `id` its row id.
#[derive(Deserialize)]
pub struct TabRef {
    pub kind: String,
    pub id: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelInput {
    pub id: Option<i64>,
    pub name: String,
    pub color: String,
    pub position: i64,
}

/// Join URL of a freshly created Teams meeting, returned to the composer.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamsMeeting {
    pub join_url: String,
}
