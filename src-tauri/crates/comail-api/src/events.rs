use comail_core::events::CoreEvent;
use serde_json::{Value, json};

/// An event's name and payload as the interface knows them (`EventMap` in
/// `src/ipc/types.ts`).
pub fn to_json(event: &CoreEvent) -> (&'static str, Value) {
    match event {
        CoreEvent::SyncProgress(p) => ("sync:progress", json!(p)),
        CoreEvent::SyncStatus(status) => ("sync:status", json!(status)),
        CoreEvent::MailNew {
            account_id,
            thread_ids,
        } => (
            "mail:new",
            json!({ "accountId": account_id, "threadIds": thread_ids }),
        ),
        CoreEvent::ActionState {
            action_id,
            kind,
            state,
            error,
            message_key,
        } => (
            "action:state",
            json!({ "actionId": action_id, "kind": kind, "state": state, "error": error, "messageKey": message_key }),
        ),
        CoreEvent::ThreadWoke { thread_id } => ("thread:woke", json!({ "threadId": thread_id })),
        CoreEvent::FollowUpDue { thread_id } => ("followup:due", json!({ "threadId": thread_id })),
        CoreEvent::NetworkState { online } => ("network:state", json!({ "online": online })),
        CoreEvent::AccountState {
            account_id,
            sync_state,
        } => (
            "account:state",
            json!({ "accountId": account_id, "syncState": sync_state }),
        ),
        CoreEvent::MailUpdated { thread_ids } => {
            ("mail:updated", json!({ "threadIds": thread_ids }))
        }
        CoreEvent::AiDraftDelta { request_id, delta } => (
            "ai:draft:token",
            json!({ "requestId": request_id, "delta": delta }),
        ),
        CoreEvent::AiTranslateDelta { request_id, delta } => (
            "ai:translate:token",
            json!({ "requestId": request_id, "delta": delta }),
        ),
        CoreEvent::AiSummaryDelta { thread_id, delta } => (
            "ai:summary:token",
            json!({ "threadId": thread_id, "delta": delta }),
        ),
        CoreEvent::CalendarUpdated { account_id } => {
            ("calendar:updated", json!({ "accountId": account_id }))
        }
        CoreEvent::CalendarEventsAdded { account_id, events } => (
            "calendar:new",
            json!({ "accountId": account_id, "events": events }),
        ),
        CoreEvent::EventReminder {
            event,
            occurrence_start,
        } => (
            "calendar:reminder",
            json!({ "event": event, "occurrenceStart": occurrence_start }),
        ),
        CoreEvent::CalendarConflict { event_id, summary } => (
            "calendar:conflict",
            json!({ "eventId": event_id, "summary": summary }),
        ),
        CoreEvent::ChangeStuck(change) => ("calendar:stuck", json!({ "change": change })),
        CoreEvent::ContactsUpdated {
            account_id,
            changed,
        } => (
            "contacts:updated",
            json!({ "accountId": account_id, "changed": changed }),
        ),
        CoreEvent::McpActivity(call) => ("mcp:activity", json!(call)),
        CoreEvent::Assistant(ev) => ("ai:chat", json!(ev)),
    }
}
