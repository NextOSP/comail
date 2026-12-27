//! MCP tools that read and change comail's own setup (settings, labels,
//! inbox tabs, snippets, automation rules) and the calendar.
//!
//! Gates (checked when listing and on every call, in tools.rs):
//! - `Settings` writes need `mcp_allow_settings`.
//! - `Calendar` writes need `mcp_allow_calendar`.
//!
//! Reads are always on, but never return secrets.
//!
//! An AI client must never be able to widen its own reach, so `update_settings`
//! refuses every `mcp*` key, API keys and OAuth app secrets no matter what.
//! For the same reason a rule that posts to a webhook is the user's alone: a
//! client reads its host only, cannot make one, and cannot change one.

use serde_json::{Map, Value, json};

use crate::Core;
use crate::models::{
    AiAutomationRule, CreateEventArgs, RsvpEventArgs, Settings, SplitRuleQuery, UpdateEventArgs,
};

use super::tools::{Group, ToolDef, ToolResult, i64_arg, opt_i64, parse_time, str_arg};

/// Settings keys an MCP client may never read back (secrets, personal) or
/// write (secrets, its own permissions, account-bound data).
const HIDDEN_KEYS: &[&str] = &[
    "googleClientSecret",
    "msClientSecret",
    "zoomClientSecret",
    "voiceProfile",
];

fn write_blocked(key: &str) -> Option<&'static str> {
    if key.starts_with("mcp") {
        return Some("MCP permissions can only be changed by the user in Slim Email Settings");
    }
    if HIDDEN_KEYS.contains(&key) || matches!(key, "googleClientId" | "msClientId" | "zoomClientId")
    {
        return Some("app credentials can only be changed by the user in Slim Email Settings");
    }
    if matches!(
        key,
        // Where AI requests go carries the stored API key and mail content;
        // undo delay, remote images and code copying are safety switches.
        "aiBaseUrl"
            | "aiZeroRetention"
            | "decisionProvider"
            | "decisionBaseUrl"
            | "decisionFormat"
            | "decisionBackups"
            | "embeddingBackend"
            | "undoSendSeconds"
            | "loadRemoteImages"
            | "copyVerificationCodes"
    ) {
        return Some(
            "this security setting can only be changed by the user in Slim Email Settings",
        );
    }
    if matches!(
        key,
        "signatures"
            | "signatureList"
            | "signatureDefaults"
            | "voiceLearnedAt"
            | "aiAutomationRules"
    ) {
        return Some(
            "use the dedicated tools for this (automation rules have their own tools; signatures are edited in Slim Email)",
        );
    }
    None
}

pub(super) fn defs() -> Vec<ToolDef> {
    vec![
        // ---- reads ----
        ToolDef {
            name: "get_settings",
            title: "Read Slim Email settings",
            description: "Return Slim Email's settings as JSON (camelCase keys), e.g. theme, \
                language, undoSendSeconds, aiModel, notificationsEnabled, keyboardShortcuts. \
                Secrets are never included. Pass `keys` to get only some of them.",
            group: Group::Read,
            destructive: false,
            schema: json!({ "type": "object", "properties": {
                "keys": { "type": "array", "items": { "type": "string" }, "description": "Only these keys." }
            } }),
        },
        ToolDef {
            name: "list_splits",
            title: "List inbox tabs",
            description: "List the split inbox tabs (id, name, position, matching query/condition, target).",
            group: Group::Read,
            destructive: false,
            schema: json!({ "type": "object", "properties": {} }),
        },
        ToolDef {
            name: "list_snippets",
            title: "List snippets",
            description: "List saved text snippets (id, name, shortcut, subject, body).",
            group: Group::Read,
            destructive: false,
            schema: json!({ "type": "object", "properties": {} }),
        },
        ToolDef {
            name: "list_automation_rules",
            title: "List automation rules",
            description: "List the AI automation rules (id, name, instruction, enabled, actions). \
                A webhook action shows its host only.",
            group: Group::Read,
            destructive: false,
            schema: json!({ "type": "object", "properties": {} }),
        },
        ToolDef {
            name: "list_calendars",
            title: "List calendars",
            description: "List connected calendars (id, account_id, name, color, read_only, enabled, is_default).",
            group: Group::Read,
            destructive: false,
            schema: json!({ "type": "object", "properties": {
                "account_id": { "type": "integer" }
            } }),
        },
        // ---- settings writes ----
        ToolDef {
            name: "update_settings",
            title: "Change Slim Email settings",
            description: "Change some settings. `changes` is an object of camelCase keys from \
                get_settings to new values, e.g. {\"theme\":\"dark\",\"undoSendSeconds\":10}. Only the \
                given keys change. MCP permissions, app credentials, signatures and automation \
                rules can't be changed here. Read get_settings first to see current values and types.",
            group: Group::Settings,
            destructive: false,
            schema: json!({ "type": "object", "properties": {
                "changes": { "type": "object", "additionalProperties": true }
            }, "required": ["changes"] }),
        },
        ToolDef {
            name: "save_label",
            title: "Create or edit a label",
            description: "Create a label (omit label_id) or rename/recolor one. color is a hex like #7c5cff.",
            group: Group::Settings,
            destructive: false,
            schema: json!({ "type": "object", "properties": {
                "label_id": { "type": "integer" },
                "name": { "type": "string" },
                "color": { "type": "string" }
            }, "required": ["name"] }),
        },
        ToolDef {
            name: "delete_label",
            title: "Delete a label",
            description: "Delete a label. Threads keep their mail; only the label is removed from them.",
            group: Group::Settings,
            destructive: true,
            schema: json!({ "type": "object", "properties": {
                "label_id": { "type": "integer" }
            }, "required": ["label_id"] }),
        },
        ToolDef {
            name: "save_split",
            title: "Create or edit an inbox tab",
            description: "Create a split inbox tab (omit split_id) or edit one. `query` matches mail: \
                {senders?: [\"@github.com\", \"bob@x.com\"], excludeSenders?, recipients?, \
                subjectContains?, labels?: [label ids], isAutomated?: bool, hasAttachment?: bool}. \
                apply_existing re-sorts mail already in the inbox (default true).",
            group: Group::Settings,
            destructive: false,
            schema: json!({ "type": "object", "properties": {
                "split_id": { "type": "integer" },
                "name": { "type": "string" },
                "position": { "type": "integer" },
                "query": { "type": "object" },
                "count_all": { "type": "boolean" },
                "apply_existing": { "type": "boolean" }
            }, "required": ["name", "query"] }),
        },
        ToolDef {
            name: "delete_split",
            title: "Delete an inbox tab",
            description: "Delete a split inbox tab; its mail returns to the other tabs.",
            group: Group::Settings,
            destructive: true,
            schema: json!({ "type": "object", "properties": {
                "split_id": { "type": "integer" }
            }, "required": ["split_id"] }),
        },
        ToolDef {
            name: "save_snippet",
            title: "Create or edit a snippet",
            description: "Create a text snippet (omit snippet_id) or edit one. shortcut is typed after ';' in the composer.",
            group: Group::Settings,
            destructive: false,
            schema: json!({ "type": "object", "properties": {
                "snippet_id": { "type": "integer" },
                "name": { "type": "string" },
                "shortcut": { "type": "string" },
                "subject": { "type": "string" },
                "body": { "type": "string" }
            }, "required": ["name", "body"] }),
        },
        ToolDef {
            name: "delete_snippet",
            title: "Delete a snippet",
            description: "Delete a text snippet.",
            group: Group::Settings,
            destructive: true,
            schema: json!({ "type": "object", "properties": {
                "snippet_id": { "type": "integer" }
            }, "required": ["snippet_id"] }),
        },
        ToolDef {
            name: "create_automation_rule",
            title: "Create an automation rule",
            description: "Describe a rule in plain language (e.g. \"archive newsletters older than a \
                week and label them Reading\"); Slim Email's planner turns it into a rule and saves it. \
                Returns the rule, or the planner's issues when it can't be automated.",
            group: Group::Settings,
            destructive: false,
            schema: json!({ "type": "object", "properties": {
                "prompt": { "type": "string" },
                "enabled": { "type": "boolean", "description": "Default true." }
            }, "required": ["prompt"] }),
        },
        ToolDef {
            name: "update_automation_rule",
            title: "Edit an automation rule",
            description: "Rename, turn on/off, or change the instruction of an automation rule. \
                A rule that sends mail to a webhook can only be changed by the user.",
            group: Group::Settings,
            destructive: false,
            schema: json!({ "type": "object", "properties": {
                "rule_id": { "type": "string" },
                "name": { "type": "string" },
                "enabled": { "type": "boolean" },
                "instruction": { "type": "string" }
            }, "required": ["rule_id"] }),
        },
        ToolDef {
            name: "delete_automation_rule",
            title: "Delete an automation rule",
            description: "Delete an automation rule.",
            group: Group::Settings,
            destructive: true,
            schema: json!({ "type": "object", "properties": {
                "rule_id": { "type": "string" }
            }, "required": ["rule_id"] }),
        },
        // ---- calendar writes ----
        ToolDef {
            name: "create_event",
            title: "Create a calendar event",
            description: "Create an event. Times are ISO 8601 (local time if no offset). Omit \
                calendar_id to use the default calendar. Attendees get an invitation.",
            group: Group::Calendar,
            destructive: false,
            schema: json!({ "type": "object", "properties": {
                "calendar_id": { "type": "integer" },
                "title": { "type": "string" },
                "start": { "type": "string" },
                "end": { "type": "string" },
                "all_day": { "type": "boolean" },
                "location": { "type": "string" },
                "description": { "type": "string" },
                "join_url": { "type": "string" },
                "online_meeting": { "type": "string", "enum": ["teams", "zoom"], "description": "Create a real meeting with the event and use its link. teams needs a Microsoft calendar, zoom a connected Zoom account." },
                "attendees": { "type": "array", "items": { "type": "string" }, "description": "Email addresses." }
            }, "required": ["title", "start", "end"] }),
        },
        ToolDef {
            name: "update_event",
            title: "Edit a calendar event",
            description: "Change an event (from list_events). Only given fields change. \
                notify (default true) sends the update to attendees.",
            group: Group::Calendar,
            destructive: false,
            schema: json!({ "type": "object", "properties": {
                "event_id": { "type": "integer" },
                "title": { "type": "string" },
                "start": { "type": "string" },
                "end": { "type": "string" },
                "all_day": { "type": "boolean" },
                "location": { "type": "string" },
                "description": { "type": "string" },
                "join_url": { "type": "string" },
                "attendees": { "type": "array", "items": { "type": "string" } },
                "notify": { "type": "boolean" }
            }, "required": ["event_id"] }),
        },
        ToolDef {
            name: "delete_event",
            title: "Delete a calendar event",
            description: "Delete an event. notify (default true) tells attendees it's cancelled.",
            group: Group::Calendar,
            destructive: true,
            schema: json!({ "type": "object", "properties": {
                "event_id": { "type": "integer" },
                "notify": { "type": "boolean" }
            }, "required": ["event_id"] }),
        },
        ToolDef {
            name: "rsvp_event",
            title: "Answer an invitation",
            description: "Reply to an event invitation: accepted, tentative or declined.",
            group: Group::Calendar,
            destructive: false,
            schema: json!({ "type": "object", "properties": {
                "event_id": { "type": "integer" },
                "response": { "type": "string", "enum": ["accepted", "tentative", "declined"] }
            }, "required": ["event_id", "response"] }),
        },
    ]
}

fn redacted(settings: &Settings) -> std::result::Result<Map<String, Value>, String> {
    let Value::Object(mut map) = serde_json::to_value(settings).map_err(|e| e.to_string())? else {
        return Err("settings did not serialize".into());
    };
    for k in HIDDEN_KEYS {
        map.remove(*k);
    }
    let rules = crate::webhook::redacted_rules(&settings.ai_automation_rules);
    map.insert("aiAutomationRules".into(), json!(rules));
    Ok(map)
}

fn emails(
    args: &Value,
    key: &str,
) -> std::result::Result<Option<Vec<crate::models::Address>>, String> {
    let Some(list) = args[key].as_array() else {
        return Ok(None);
    };
    let mut out = Vec::new();
    for v in list {
        let raw = v
            .as_str()
            .ok_or_else(|| format!("{key} must be email strings"))?;
        out.push(super::tools::parse_address(raw)?);
    }
    Ok(Some(out))
}

fn opt_str(args: &Value, key: &str) -> Option<String> {
    args[key].as_str().map(str::to_string)
}

/// Handle one of this module's tools, or `None` when `name` isn't ours.
pub(super) async fn call(core: &Core, name: &str, args: &Value) -> Option<ToolResult> {
    let out: std::result::Result<Value, String> = match name {
        "get_settings" => async {
            let mut map = redacted(&core.get_settings().await?)?;
            if let Some(keys) = args["keys"].as_array() {
                let want: Vec<&str> = keys.iter().filter_map(Value::as_str).collect();
                map.retain(|k, _| want.contains(&k.as_str()));
            }
            Ok(Value::Object(map))
        }
        .await,
        "list_splits" => async { Ok(json!(core.list_splits().await?)) }.await,
        "list_snippets" => async { Ok(json!(core.list_snippets().await?)) }.await,
        "list_automation_rules" => async {
            let rules = core.get_settings().await?.ai_automation_rules;
            Ok(json!(crate::webhook::redacted_rules(&rules)))
        }
        .await,
        "list_calendars" => async { Ok(json!(core.list_calendars(opt_i64(args, "account_id")).await?)) }.await,

        "update_settings" => async {
            let changes = args["changes"].as_object().ok_or("changes must be an object")?;
            if changes.is_empty() {
                return Err("changes is empty".to_string());
            }
            let current = core.get_settings().await?;
            let Value::Object(mut base) = serde_json::to_value(&current).map_err(|e| e.to_string())? else {
                return Err("settings did not serialize".into());
            };
            for (k, v) in changes {
                if let Some(why) = write_blocked(k) {
                    return Err(format!("{k}: {why}"));
                }
                if !base.contains_key(k) {
                    return Err(format!("unknown setting: {k} (see get_settings for the keys)"));
                }
                base.insert(k.clone(), v.clone());
            }
            let next: Settings = serde_json::from_value(Value::Object(base))
                .map_err(|e| format!("invalid value: {e}"))?;
            core.store_settings(next).await?;
            Ok(json!({ "status": "saved", "changed": changes.keys().collect::<Vec<_>>() }))
        }
        .await,

        "save_label" => async {
            let name = str_arg(args, "name")?;
            let id = opt_i64(args, "label_id");
            let labels = core.list_labels().await?;
            let existing = id.and_then(|id| labels.iter().find(|l| l.id == id));
            if id.is_some() && existing.is_none() {
                return Err("no label with that label_id".into());
            }
            let color = opt_str(args, "color")
                .or_else(|| existing.map(|l| l.color.clone()))
                .unwrap_or_else(|| "#7c5cff".into());
            let position = existing
                .map(|l| l.position)
                .unwrap_or_else(|| labels.iter().map(|l| l.position).max().unwrap_or(0) + 1);
            Ok(json!(core.save_label(id, name, color, position).await?))
        }
        .await,
        "delete_label" => async {
            core.delete_label(i64_arg(args, "label_id")?).await?;
            Ok(json!({ "status": "deleted" }))
        }
        .await,

        "save_split" => async {
            let name = str_arg(args, "name")?;
            let id = opt_i64(args, "split_id");
            let splits = core.list_splits().await?;
            let existing = id.and_then(|id| splits.iter().find(|s| s.id == id)).cloned();
            if id.is_some() && existing.is_none() {
                return Err("no inbox tab with that split_id".into());
            }
            let query: SplitRuleQuery = serde_json::from_value(args["query"].clone())
                .map_err(|e| format!("invalid query: {e}"))?;
            let position = opt_i64(args, "position")
                .or(existing.as_ref().map(|s| s.position))
                .unwrap_or_else(|| splits.iter().map(|s| s.position).max().unwrap_or(0) + 1);
            let saved = core
                .save_split_if_current(
                    id,
                    name,
                    position,
                    query,
                    existing.as_ref().and_then(|s| s.condition.clone()),
                    existing.as_ref().and_then(|s| s.target),
                    existing.as_ref().and_then(|s| s.ai.clone()),
                    args["count_all"]
                        .as_bool()
                        .or(existing.as_ref().map(|s| s.count_all))
                        .unwrap_or(false),
                    args["apply_existing"].as_bool().unwrap_or(true),
                    existing,
                )
                .await?;
            Ok(json!(saved))
        }
        .await,
        "delete_split" => async {
            core.delete_split(i64_arg(args, "split_id")?, true).await?;
            Ok(json!({ "status": "deleted" }))
        }
        .await,

        "save_snippet" => async {
            let saved = core
                .save_snippet(
                    opt_i64(args, "snippet_id"),
                    str_arg(args, "name")?,
                    opt_str(args, "shortcut").filter(|s| !s.trim().is_empty()),
                    opt_str(args, "subject").filter(|s| !s.trim().is_empty()),
                    str_arg(args, "body")?,
                )
                .await?;
            Ok(json!(saved))
        }
        .await,
        "delete_snippet" => async {
            core.delete_snippet(i64_arg(args, "snippet_id")?).await?;
            Ok(json!({ "status": "deleted" }))
        }
        .await,

        "create_automation_rule" => async {
            let prompt = str_arg(args, "prompt")?;
            let plan = core.ai_plan_automation(prompt.clone()).await?;
            if !plan.supported || plan.actions.is_empty() {
                return Ok(json!({ "status": "not_supported", "summary": plan.summary, "issues": plan.issues }));
            }
            // A rule acts on every new message, so one that archives, trashes,
            // marks or stars mail needs the permission to do that directly.
            let mut settings = core.get_settings().await?;
            let acts = plan
                .actions
                .iter()
                .any(|a| matches!(a.kind.as_str(), "archive" | "trash" | "mark_read" | "star"));
            if acts && !settings.mcp_allow_actions {
                return Err(
                    "this rule would archive, trash, mark or star mail, and actions are turned off. \
                     The user can allow them in Slim Email Settings > AI clients (MCP)."
                        .into(),
                );
            }
            let rule = AiAutomationRule {
                id: format!("automation-{}", crate::models::now_ms()),
                name: plan.name.clone(),
                source_prompt: prompt,
                instruction: plan.instruction.clone(),
                enabled: args["enabled"].as_bool().unwrap_or(true),
                actions: plan.actions.clone(),
                condition: None,
                min_confidence: None,
                read_body: false,
            };
            settings.ai_automation_rules.push(rule.clone());
            core.store_settings(settings).await?;
            Ok(json!({ "status": "saved", "rule": rule, "summary": plan.summary, "issues": plan.issues }))
        }
        .await,
        "update_automation_rule" => async {
            let id = str_arg(args, "rule_id")?;
            let mut settings = core.get_settings().await?;
            let rule = settings
                .ai_automation_rules
                .iter_mut()
                .find(|r| r.id == id)
                .ok_or("no automation rule with that rule_id")?;
            // Which mail leaves the device is the user's call, not a client's.
            if crate::webhook::has_webhook(rule) {
                return Err(
                    "this rule sends mail to a webhook; only the user can change it, in Slim Email Settings"
                        .into(),
                );
            }
            if let Some(v) = opt_str(args, "name") {
                rule.name = v;
            }
            if let Some(v) = args["enabled"].as_bool() {
                rule.enabled = v;
            }
            if let Some(v) = opt_str(args, "instruction") {
                rule.instruction = v;
            }
            let out = json!(rule);
            core.store_settings(settings).await?;
            Ok(out)
        }
        .await,
        "delete_automation_rule" => async {
            let id = str_arg(args, "rule_id")?;
            let mut settings = core.get_settings().await?;
            let before = settings.ai_automation_rules.len();
            settings.ai_automation_rules.retain(|r| r.id != id);
            if settings.ai_automation_rules.len() == before {
                return Err("no automation rule with that rule_id".into());
            }
            core.store_settings(settings).await?;
            Ok(json!({ "status": "deleted" }))
        }
        .await,

        "create_event" => async {
            let calendars = core.list_calendars(None).await?;
            let cal = match opt_i64(args, "calendar_id") {
                Some(id) => calendars.iter().find(|c| c.id == id).ok_or("no calendar with that calendar_id")?,
                None => calendars
                    .iter()
                    .filter(|c| c.enabled && !c.read_only)
                    .max_by_key(|c| c.is_default)
                    .ok_or("no writable calendar is connected")?,
            };
            if cal.read_only {
                return Err("that calendar is read-only".into());
            }
            let ev = core
                .create_event(CreateEventArgs {
                    account_id: cal.account_id,
                    calendar_id: Some(cal.id),
                    summary: str_arg(args, "title")?,
                    description: opt_str(args, "description"),
                    location: opt_str(args, "location"),
                    join_url: opt_str(args, "join_url"),
                    starts_at: parse_time(&str_arg(args, "start")?)?,
                    ends_at: parse_time(&str_arg(args, "end")?)?,
                    all_day: args["all_day"].as_bool().unwrap_or(false),
                    attendees: emails(args, "attendees")?.unwrap_or_default(),
                    online_meeting: opt_str(args, "online_meeting"),
                })
                .await?;
            Ok(json!(ev))
        }
        .await,
        "update_event" => async {
            let event_id = i64_arg(args, "event_id")?;
            // Start from the stored event so omitted fields keep their values.
            let cur = core
                .db
                .read(move |conn| crate::db::repo::calendar::get(conn, event_id))
                .await?
                .ok_or("no event with that event_id")?;
            let cur_json = json!(cur);
            let s = |k: &str| cur_json[k].as_str().map(str::to_string);
            let ev = core
                .update_event(UpdateEventArgs {
                    expected: Some(crate::models::CalendarEditSnapshot::from(&cur)),
                    event_id,
                    summary: opt_str(args, "title").or_else(|| s("summary")).unwrap_or_default(),
                    description: opt_str(args, "description").or_else(|| s("description")),
                    location: opt_str(args, "location").or_else(|| s("location")),
                    join_url: opt_str(args, "join_url").or_else(|| s("joinUrl")),
                    starts_at: match args["start"].as_str() {
                        Some(t) => parse_time(t)?,
                        None => cur_json["startsAt"].as_i64().unwrap_or_default(),
                    },
                    ends_at: match args["end"].as_str() {
                        Some(t) => parse_time(t)?,
                        None => cur_json["endsAt"].as_i64().unwrap_or_default(),
                    },
                    all_day: args["all_day"]
                        .as_bool()
                        .unwrap_or_else(|| cur_json["allDay"].as_bool().unwrap_or(false)),
                    attendees: match emails(args, "attendees")? {
                        Some(a) => a,
                        None => serde_json::from_value(cur_json["attendees"].clone()).unwrap_or_default(),
                    },
                    notify: args["notify"].as_bool().unwrap_or(true),
                    online_meeting: None,
                })
                .await?;
            Ok(json!(ev))
        }
        .await,
        "delete_event" => async {
            core.delete_event(i64_arg(args, "event_id")?, args["notify"].as_bool().unwrap_or(true))
                .await?;
            Ok(json!({ "status": "deleted" }))
        }
        .await,
        "rsvp_event" => async {
            let ev = core
                .rsvp_event(RsvpEventArgs {
                    event_id: i64_arg(args, "event_id")?,
                    response: str_arg(args, "response")?,
                })
                .await?;
            Ok(json!(ev))
        }
        .await,
        _ => return None,
    };
    Some(out.map(|v| v.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_cannot_widen_its_own_permissions_or_touch_secrets() {
        for k in [
            "mcpAllowSend",
            "mcpAllowSettings",
            "mcpEnabled",
            "mcpInstructions",
            "googleClientSecret",
            "msClientSecret",
            "aiBaseUrl",
            "decisionBaseUrl",
            "decisionProvider",
            "decisionBackups",
            "undoSendSeconds",
            "loadRemoteImages",
        ] {
            assert!(write_blocked(k).is_some(), "{k} should be blocked");
        }
        for k in ["theme", "aiModel", "language"] {
            assert!(write_blocked(k).is_none(), "{k} should be allowed");
        }
    }

    #[test]
    fn reads_never_include_secrets() {
        let s: Settings = serde_json::from_value(json!({
            "theme": "light", "undoSendSeconds": 5, "loadRemoteImages": false,
            "googleClientSecret": "gs", "msClientSecret": "ms", "voiceProfile": "v"
        }))
        .unwrap();
        let map = redacted(&s).unwrap();
        let text = Value::Object(map).to_string();
        assert!(
            !text.contains("\"gs\"") && !text.contains("\"ms\"") && !text.contains("voiceProfile")
        );
    }

    #[test]
    fn reads_show_the_host_of_a_webhook_only() {
        let s: Settings = serde_json::from_value(json!({
            "theme": "light", "undoSendSeconds": 5, "loadRemoteImages": false,
            "aiAutomationRules": [{ "id": "r", "name": "R", "instruction": "", "actions": [
                { "kind": "webhook", "value": "https://hooks.example/services/s3cret" }
            ] }]
        }))
        .unwrap();
        let text = Value::Object(redacted(&s).unwrap()).to_string();
        assert!(text.contains("\"https://hooks.example\""));
        assert!(!text.contains("s3cret"));
    }
}
