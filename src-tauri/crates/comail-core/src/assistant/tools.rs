//! What the assistant may call, and what the user sees before an action runs.
//!
//! Reads run on their own. Actions (drafts, sending, organizing, calendar)
//! stop on an approval card built by [`preview`]; they run through the same
//! handlers as the MCP server, as [`Caller::Assistant`].

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::Core;
use crate::db::repo;
use crate::mcp::tools::{self as mcp_tools, Caller};
use crate::models::Address;

/// Mail and calendar reads the assistant runs without asking, served by the
/// MCP handlers. `search_inbox` and `read_email` are the assistant's own.
const MCP_READS: &[&str] = &[
    "list_threads",
    "list_events",
    "unread_counts",
    "inbox_brief",
    "search_contacts",
    "list_labels",
    "list_folders",
    "list_accounts",
];

/// Changes that wait for the user's approval.
pub(crate) const ACTIONS: &[&str] = &[
    "create_draft",
    "create_reply_draft",
    "update_draft",
    "send_draft",
    "modify_threads",
    "create_event",
    "rsvp_event",
];

pub(crate) fn is_action(name: &str) -> bool {
    ACTIONS.contains(&name)
}

/// The tool list in OpenAI function-calling shape.
pub(crate) fn catalog() -> Value {
    let mut tools = vec![
        json!({
            "type": "function",
            "function": {
                "name": "search_inbox",
                "description": "Search the user's mailbox, combining meaning-based and keyword search. \
                    Returns numbered excerpts you cite as [n]; numbers stay the same for the whole chat. \
                    Call it several times with reworded or narrower queries when needed. Supports \
                    operators mixed with keywords: from:alice, from:me, to:bob, label:work, subject:invoice, \
                    is:unread, is:starred, is:replied, has:attachment, last:7d, last:month, \
                    after:2026-01-31, before:2026-03-01, older_than:1y, sort:newest, -word.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "Keywords and/or operators." },
                        "limit": { "type": "integer", "description": "Maximum results (1-8)." }
                    },
                    "required": ["query"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "read_email",
                "description": "Read a whole conversation with full bodies: by citation number n, or by \
                    thread_id (from list_threads). Lists each message's message_id, which \
                    create_reply_draft needs. Use it whenever details matter or an excerpt is cut off.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "n": { "type": "integer", "description": "Citation number of an excerpt." },
                        "thread_id": { "type": "integer", "description": "A thread id from list_threads." }
                    }
                }
            }
        }),
    ];
    for def in mcp_tools::all_defs() {
        if !MCP_READS.contains(&def.name) && !is_action(def.name) {
            continue;
        }
        let mut schema = def.schema.clone();
        if def.name == "modify_threads" {
            // Never offered: permanent deletion stays out of the assistant.
            if let Some(list) = schema["properties"]["action"]["enum"].as_array_mut() {
                list.retain(|v| v != "delete_permanently");
            }
        }
        let mut description = def.description.to_string();
        if is_action(def.name) {
            description.push_str(
                " The user sees exactly what will happen and approves or rejects it before it runs.",
            );
        }
        tools.push(json!({
            "type": "function",
            "function": { "name": def.name, "description": description, "parameters": schema }
        }));
    }
    Value::Array(tools)
}

/// One thread an action would touch.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PreviewThread {
    pub subject: String,
    pub from: String,
}

/// What an action will do, shown on its approval card.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ApprovalPreview {
    /// A new draft, a reply draft or an edited draft. Nothing is sent.
    Draft {
        to: Vec<String>,
        cc: Vec<String>,
        subject: String,
        body: String,
        /// Subject of the email this replies to.
        #[serde(rename = "replyTo")]
        reply_to: Option<String>,
        /// Set when an existing draft changes.
        #[serde(rename = "draftId")]
        draft_id: Option<i64>,
    },
    /// Sending a saved draft, after the undo delay.
    Send {
        to: Vec<String>,
        cc: Vec<String>,
        subject: String,
        body: String,
        #[serde(rename = "undoSeconds")]
        undo_seconds: i64,
    },
    /// Archive, label, move, snooze, mark read... on some threads.
    Threads {
        action: String,
        /// Label or folder name for add_label / remove_label / move.
        target: Option<String>,
        until: Option<String>,
        threads: Vec<PreviewThread>,
    },
    Event {
        title: String,
        start: String,
        end: String,
        location: Option<String>,
        attendees: Vec<String>,
    },
    Rsvp {
        title: Option<String>,
        response: String,
    },
}

fn addr(a: &Address) -> String {
    match a.name.as_deref().filter(|n| !n.trim().is_empty()) {
        Some(name) => format!("{name} <{}>", a.email),
        None => a.email.clone(),
    }
}

fn addrs(list: &[Address]) -> Vec<String> {
    list.iter().map(addr).collect()
}

fn s(args: &Value, key: &str) -> String {
    args[key].as_str().unwrap_or("").to_string()
}

fn int(args: &Value, key: &str) -> Result<i64, String> {
    args[key]
        .as_i64()
        .or_else(|| args[key].as_str().and_then(|v| v.trim().parse().ok()))
        .ok_or_else(|| format!("{key} is required"))
}

/// Build the approval card for an action. `Err` goes back to the model.
pub(crate) async fn preview(
    core: &Core,
    name: &str,
    args: &Value,
) -> Result<ApprovalPreview, String> {
    let settings = core.get_settings().await.map_err(|e| e.to_string())?;
    mcp_tools::check(Caller::Assistant, name, args, &settings)?;
    Ok(match name {
        "create_draft" => ApprovalPreview::Draft {
            to: addrs(&mcp_tools::addrs_arg(args, "to")?),
            cc: addrs(&mcp_tools::addrs_arg(args, "cc")?),
            subject: s(args, "subject"),
            body: s(args, "body"),
            reply_to: None,
            draft_id: None,
        },
        "create_reply_draft" => {
            let message_id = int(args, "message_id")?;
            let original = core
                .prepare_compose_source(message_id, false)
                .await
                .map_err(|e| e.to_string())?;
            let own: Vec<String> = core
                .list_accounts()
                .await
                .map_err(|e| e.to_string())?
                .into_iter()
                .map(|a| a.email.to_lowercase())
                .collect();
            let reply_all = args["reply_all"].as_bool().unwrap_or(false);
            let draft = mcp_tools::reply_draft(&original, &s(args, "body"), reply_all, &own);
            ApprovalPreview::Draft {
                to: addrs(&draft.to),
                cc: addrs(&draft.cc),
                subject: draft.subject,
                body: draft.body_text,
                reply_to: Some(original.subject.clone()),
                draft_id: None,
            }
        }
        "update_draft" => {
            let draft_id = int(args, "draft_id")?;
            let draft = core.get_draft(draft_id).await.map_err(|e| e.to_string())?;
            let to = if args.get("to").is_some() {
                mcp_tools::addrs_arg(args, "to")?
            } else {
                draft.to
            };
            let cc = if args.get("cc").is_some() {
                mcp_tools::addrs_arg(args, "cc")?
            } else {
                draft.cc
            };
            ApprovalPreview::Draft {
                to: addrs(&to),
                cc: addrs(&cc),
                subject: args["subject"]
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or(draft.subject),
                body: args["body"]
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or(draft.body_text),
                reply_to: None,
                draft_id: Some(draft_id),
            }
        }
        "send_draft" => {
            let draft = core
                .get_draft(int(args, "draft_id")?)
                .await
                .map_err(|e| e.to_string())?;
            ApprovalPreview::Send {
                to: addrs(&draft.to),
                cc: addrs(&draft.cc),
                subject: draft.subject,
                body: draft.body_text,
                undo_seconds: settings.undo_send_seconds.max(10),
            }
        }
        "modify_threads" => {
            let ids: Vec<i64> = serde_json::from_value(args["thread_ids"].clone())
                .map_err(|_| "thread_ids must be an array of integers".to_string())?;
            if ids.is_empty() {
                return Err("thread_ids is empty".into());
            }
            let threads = core
                .db
                .read(move |conn| {
                    let mut out = Vec::new();
                    for id in ids {
                        if let Some(t) = repo::threads::get_summary(conn, id)? {
                            let from = t
                                .participants
                                .first()
                                .map(|a| a.name.clone().unwrap_or_else(|| a.email.clone()))
                                .unwrap_or_default();
                            out.push(PreviewThread {
                                subject: t.subject,
                                from,
                            });
                        }
                    }
                    Ok(out)
                })
                .await
                .map_err(|e| e.to_string())?;
            if threads.is_empty() {
                return Err("none of those thread_ids exist".into());
            }
            let target = if let Some(label_id) = args["label_id"].as_i64() {
                core.list_labels()
                    .await
                    .ok()
                    .and_then(|ls| ls.into_iter().find(|l| l.id == label_id).map(|l| l.name))
            } else if let Some(folder_id) = args["folder_id"].as_i64() {
                core.list_folders(None).await.ok().and_then(|fs| {
                    fs.into_iter()
                        .find(|f| f.id == folder_id)
                        .map(|f| f.display_name)
                })
            } else {
                None
            };
            ApprovalPreview::Threads {
                action: s(args, "action"),
                target,
                until: args["snooze_until"].as_str().map(str::to_string),
                threads,
            }
        }
        "create_event" => ApprovalPreview::Event {
            title: s(args, "title"),
            start: s(args, "start"),
            end: s(args, "end"),
            location: args["location"].as_str().map(str::to_string),
            attendees: args["attendees"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
        },
        "rsvp_event" => {
            let event_id = int(args, "event_id")?;
            let now = crate::models::now_ms();
            let title = core
                .list_events(now - 90 * 86_400_000, now + 365 * 86_400_000)
                .await
                .ok()
                .and_then(|evs| evs.into_iter().find(|e| e.id == event_id))
                .and_then(|e| e.summary);
            ApprovalPreview::Rsvp {
                title,
                response: s(args, "response"),
            }
        }
        other => return Err(format!("{other} is not an action")),
    })
}

/// Run a read served by the MCP handlers.
pub(crate) async fn run_read(core: &Core, name: &str, args: Value) -> Result<String, String> {
    if !MCP_READS.contains(&name) {
        return Err(format!("unknown tool: {name}"));
    }
    mcp_tools::call_as(core, Caller::Assistant, name, args).await
}

/// Run an approved action.
pub(crate) async fn run_action(core: &Core, name: &str, args: Value) -> Result<String, String> {
    if !is_action(name) {
        return Err(format!("{name} is not an action"));
    }
    mcp_tools::call_as(core, Caller::Assistant, name, args).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_offers_reads_and_actions_but_never_permanent_delete() {
        let tools = catalog();
        let names: Vec<&str> = tools
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["function"]["name"].as_str().unwrap())
            .collect();
        for want in [
            "search_inbox",
            "read_email",
            "list_threads",
            "create_reply_draft",
            "modify_threads",
            "send_draft",
        ] {
            assert!(names.contains(&want), "missing {want}");
        }
        // Setup tools are never offered.
        assert!(!names.contains(&"update_settings"));
        assert!(!names.contains(&"delete_draft"));
        let modify = tools
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["function"]["name"] == "modify_threads")
            .unwrap();
        let actions = modify["function"]["parameters"]["properties"]["action"]["enum"]
            .as_array()
            .unwrap();
        assert!(actions.iter().any(|a| a == "archive"));
        assert!(!actions.iter().any(|a| a == "delete_permanently"));
    }

    #[test]
    fn assistant_policy_skips_toggles_but_never_deletes_permanently() {
        let mut settings = crate::models::Settings {
            mcp_allow_actions: false,
            mcp_allow_send: false,
            ..Default::default()
        };
        let archive = json!({ "thread_ids": [1], "action": "archive" });
        // MCP clients still follow the toggles.
        assert!(mcp_tools::check(Caller::Mcp, "modify_threads", &archive, &settings).is_err());
        assert!(mcp_tools::check(Caller::Assistant, "modify_threads", &archive, &settings).is_ok());
        assert!(
            mcp_tools::check(
                Caller::Assistant,
                "send_draft",
                &json!({ "draft_id": 1 }),
                &settings
            )
            .is_ok()
        );

        settings.mcp_allow_actions = true;
        settings.mcp_allow_permanent_delete = true;
        let wipe = json!({ "thread_ids": [1], "action": "delete_permanently" });
        assert!(mcp_tools::check(Caller::Mcp, "modify_threads", &wipe, &settings).is_ok());
        assert!(mcp_tools::check(Caller::Assistant, "modify_threads", &wipe, &settings).is_err());
    }

    #[test]
    fn preview_serializes_with_a_kind_tag() {
        let p = ApprovalPreview::Threads {
            action: "archive".into(),
            target: None,
            until: None,
            threads: vec![PreviewThread {
                subject: "Quote".into(),
                from: "Lan".into(),
            }],
        };
        let v = serde_json::to_value(&p).unwrap();
        assert_eq!(v["kind"], "threads");
        assert_eq!(v["threads"][0]["subject"], "Quote");
        let back: ApprovalPreview = serde_json::from_value(v).unwrap();
        assert_eq!(back, p);
    }
}
