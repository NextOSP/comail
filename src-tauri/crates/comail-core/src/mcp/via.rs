//! The mailbox as the tools change it.
//!
//! On a computer that has the mail itself, that is the [`Core`]. One that uses
//! a server only has a copy: what is read comes from the copy, and what is
//! changed is run like the interface's own commands, which reach the server at
//! once or when it can be reached. Writing to the copy directly would leave it
//! and the server saying different things.

use std::future::Future;
use std::ops::Deref;
use std::pin::Pin;
use std::sync::Arc;

use comail_protocol::ops::IdKind;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::Core;
use crate::db::repo;
use crate::error::{CoreError, Result};
use crate::models::*;

/// Runs one of the interface's commands, with the arguments it would send.
pub type Commands = Arc<
    dyn Fn(&'static str, Value) -> Pin<Box<dyn Future<Output = Result<Value>> + Send>>
        + Send
        + Sync,
>;

/// A [`Core`] whose changes go the way they have to. What isn't listed here
/// only reads.
pub(crate) struct Via<'a>(pub &'a Core);

impl Deref for Via<'_> {
    type Target = Core;
    fn deref(&self) -> &Core {
        self.0
    }
}

/// One field of what a command answers.
fn field<T: DeserializeOwned>(mut reply: Value, name: &str) -> Result<T> {
    Ok(serde_json::from_value(reply[name].take())?)
}

impl Via<'_> {
    /// How to run commands on a copy; `None` where the Core does it itself.
    async fn commands(&self) -> Result<Option<Commands>> {
        if self.0.role != crate::SyncRole::Replica {
            return Ok(None);
        }
        let commands = self.0.commands.read().await.clone();
        commands.map(Some).ok_or_else(|| {
            CoreError::Network("Slim Email is still connecting to its server; try again".into())
        })
    }

    /// Things made here while offline get another id once the server has them.
    /// An AI app may still use the first.
    pub async fn current_ids(&self, args: &mut Value) -> Result<()> {
        if self.0.role != crate::SyncRole::Replica {
            return Ok(());
        }
        let mut given = args.take();
        *args = self
            .0
            .db
            .read(move |conn| {
                for (name, kind) in [
                    ("thread_id", IdKind::Thread),
                    ("thread_ids", IdKind::Thread),
                    ("message_id", IdKind::Draft),
                    ("draft_id", IdKind::Draft),
                    ("event_id", IdKind::Event),
                    ("action_ids", IdKind::Action),
                ] {
                    let ids: Vec<&mut Value> = match given.get_mut(name) {
                        Some(Value::Array(ids)) => ids.iter_mut().collect(),
                        Some(id) => vec![id],
                        None => continue,
                    };
                    for id in ids {
                        if let Some(old) = id.as_i64().filter(|n| *n < 0)
                            && let Some(new) = crate::replication::resolve_id(conn, "", kind, old)?
                        {
                            *id = new.into();
                        }
                    }
                }
                Ok(given)
            })
            .await?;
        Ok(())
    }

    /// Get a message's body when it isn't here. A copy waits for the server's
    /// answer; otherwise it is downloaded for the next time it is asked for.
    pub async fn complete(&self, m: &mut MessageDetail) {
        if m.body_state != "none" && m.body_state != "fetching" {
            return;
        }
        match self.commands().await {
            Ok(None) => self.0.request_body(m.account_id, m.id).await,
            Ok(Some(run)) => {
                if let Ok(there) = run("get_body", json!({ "messageId": m.id })).await {
                    fill(m, there);
                }
            }
            Err(_) => {}
        }
    }

    pub async fn search(
        &self,
        query: String,
        account_id: Option<i64>,
        limit: i64,
    ) -> Result<Vec<ThreadSummary>> {
        let Some(run) = self.commands().await? else {
            return Ok(self.0.search(query, account_id, limit).await?.threads);
        };
        let args = json!({ "args": { "query": query, "accountId": account_id, "limit": limit } });
        let found = run("search", args).await?;
        let ids: Vec<i64> = found["threads"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| t["id"].as_i64())
            .collect();
        self.0
            .db
            .read(move |conn| repo::threads::get_summaries(conn, &ids))
            .await
    }

    pub async fn prepare_compose_source(
        &self,
        message_id: i64,
        forward: bool,
    ) -> Result<MessageDetail> {
        let Some(run) = self.commands().await? else {
            return self.0.prepare_compose_source(message_id, forward).await;
        };
        let args = json!({ "messageId": message_id, "forward": forward });
        let there = run("prepare_compose_source", args).await?;
        let mut m = self
            .0
            .db
            .read(move |conn| repo::messages::detail(conn, message_id))
            .await?;
        fill(&mut m, there);
        Ok(m)
    }

    pub async fn save_draft(&self, args: SaveDraftArgs) -> Result<i64> {
        match self.commands().await? {
            None => self.0.save_draft(args).await,
            Some(run) => field(run("save_draft", json!({ "args": args })).await?, "draftId"),
        }
    }

    pub async fn delete_draft(&self, draft_id: i64) -> Result<()> {
        match self.commands().await? {
            None => self.0.delete_draft(draft_id).await,
            Some(run) => run("delete_draft", json!({ "draftId": draft_id }))
                .await
                .map(|_| ()),
        }
    }

    pub async fn queue_send(&self, args: QueueSendArgs) -> Result<QueueSendResult> {
        match self.commands().await? {
            None => self.0.queue_send(args).await,
            Some(run) => Ok(serde_json::from_value(
                run("queue_send", json!({ "args": args })).await?,
            )?),
        }
    }

    pub async fn perform_action(&self, args: PerformActionArgs) -> Result<ActionResult> {
        match self.commands().await? {
            None => self.0.perform_action(args).await,
            Some(run) => Ok(serde_json::from_value(
                run("perform_action", json!({ "args": args })).await?,
            )?),
        }
    }

    pub async fn store_settings(&self, settings: Settings) -> Result<()> {
        match self.commands().await? {
            None => self.0.store_settings(settings).await,
            Some(run) => run("set_settings", json!({ "settings": settings }))
                .await
                .map(|_| ()),
        }
    }

    pub async fn save_label(
        &self,
        id: Option<i64>,
        name: String,
        color: String,
        position: i64,
    ) -> Result<Value> {
        match self.commands().await? {
            None => Ok(json!(self.0.save_label(id, name, color, position).await?)),
            Some(run) => {
                let label = json!({ "id": id, "name": name, "color": color, "position": position });
                run("save_label", json!({ "label": label })).await
            }
        }
    }

    pub async fn delete_label(&self, label_id: i64) -> Result<()> {
        match self.commands().await? {
            None => self.0.delete_label(label_id).await,
            Some(run) => run("delete_label", json!({ "labelId": label_id }))
                .await
                .map(|_| ()),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn save_split_if_current(
        &self,
        id: Option<i64>,
        name: String,
        position: i64,
        query: SplitRuleQuery,
        condition: Option<RuleCondition>,
        target: Option<RouteKey>,
        ai: Option<AiCheck>,
        count_all: bool,
        apply_existing: bool,
        expected: Option<SplitRule>,
    ) -> Result<Value> {
        let Some(run) = self.commands().await? else {
            return Ok(json!(
                self.0
                    .save_split_if_current(
                        id,
                        name,
                        position,
                        query,
                        condition,
                        target,
                        ai,
                        count_all,
                        apply_existing,
                        expected,
                    )
                    .await?
            ));
        };
        let split = json!({
            "id": id, "name": name, "position": position, "query": query, "condition": condition,
            "target": target, "ai": ai, "countAll": count_all,
        });
        run(
            "save_split",
            json!({ "split": split, "applyExisting": apply_existing, "expected": expected }),
        )
        .await
    }

    pub async fn delete_split(&self, split_id: i64, apply_existing: bool) -> Result<()> {
        match self.commands().await? {
            None => self.0.delete_split(split_id, apply_existing).await,
            Some(run) => {
                let args = json!({ "splitId": split_id, "applyExisting": apply_existing });
                run("delete_split", args).await.map(|_| ())
            }
        }
    }

    pub async fn save_snippet(
        &self,
        id: Option<i64>,
        name: String,
        shortcut: Option<String>,
        subject: Option<String>,
        body_text: String,
    ) -> Result<Value> {
        match self.commands().await? {
            None => Ok(json!(
                self.0
                    .save_snippet(id, name, shortcut, subject, body_text)
                    .await?
            )),
            Some(run) => {
                let snippet = json!({
                    "id": id, "name": name, "shortcut": shortcut, "subject": subject,
                    "bodyText": body_text,
                });
                run("save_snippet", json!({ "snippet": snippet })).await
            }
        }
    }

    pub async fn delete_snippet(&self, snippet_id: i64) -> Result<()> {
        match self.commands().await? {
            None => self.0.delete_snippet(snippet_id).await,
            Some(run) => run("delete_snippet", json!({ "snippetId": snippet_id }))
                .await
                .map(|_| ()),
        }
    }

    pub async fn ai_plan_automation(&self, prompt: String) -> Result<AiAutomationPlan> {
        match self.commands().await? {
            None => self.0.ai_plan_automation(prompt).await,
            Some(run) => Ok(serde_json::from_value(
                run("ai_plan_automation", json!({ "prompt": prompt })).await?,
            )?),
        }
    }

    pub async fn create_event(&self, args: CreateEventArgs) -> Result<Value> {
        match self.commands().await? {
            None => Ok(json!(self.0.create_event(args).await?)),
            Some(run) => run("create_event", json!({ "args": args })).await,
        }
    }

    pub async fn update_event(&self, args: UpdateEventArgs) -> Result<Value> {
        match self.commands().await? {
            None => Ok(json!(self.0.update_event(args).await?)),
            Some(run) => run("update_event", json!({ "args": args })).await,
        }
    }

    pub async fn delete_event(&self, event_id: i64, notify: bool) -> Result<()> {
        match self.commands().await? {
            None => self.0.delete_event(event_id, notify).await.map(|_| ()),
            Some(run) => {
                let args = json!({ "eventId": event_id, "notify": notify });
                run("delete_event", args).await.map(|_| ())
            }
        }
    }

    pub async fn rsvp_event(&self, args: RsvpEventArgs) -> Result<Value> {
        match self.commands().await? {
            None => Ok(json!(self.0.rsvp_event(args).await?)),
            Some(run) => run("rsvp_event", json!({ "args": args })).await,
        }
    }
}

/// Add what the server has of a message and the copy may lack.
fn fill(m: &mut MessageDetail, mut there: Value) {
    let mut text = |name: &str| serde_json::from_value::<Option<String>>(there[name].take()).ok();
    if let Some(Some(state)) = text("bodyState") {
        m.body_state = state;
    }
    if let Some(Some(body)) = text("textBody") {
        m.text_body = Some(body);
    }
    if let Some(Some(body)) = text("htmlBody") {
        m.html_body = Some(body);
    }
    if let Ok(Some(reply_to)) = serde_json::from_value(there["replyTo"].take()) {
        m.reply_to = Some(reply_to);
    }
}

impl Core {
    /// Let the MCP server of a copy make changes, and start it if it is on. It
    /// stays off until then.
    pub async fn lend_commands(&self, commands: Commands) -> Result<()> {
        *self.commands.write().await = Some(commands);
        self.mcp_apply_settings().await
    }

    /// Run a tool as an AI app that is connected would.
    pub async fn mcp_tool(&self, name: &str, args: Value) -> std::result::Result<String, String> {
        super::tools::call_as(self, super::tools::Caller::Mcp, name, args).await
    }
}
