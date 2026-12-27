use comail_core::events::CoreEvent;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::sync::broadcast::{Receiver, error::RecvError};

/// Hand every event to the interface until the engine ends. Bursts of
/// `mail:updated` become one, so a large sync doesn't redraw it all the time.
pub async fn forward(mut events: Receiver<CoreEvent>, emit: impl Fn(&str, Value)) {
    let mut changed: Vec<i64> = Vec::new();
    // Apart from the ids: an update without any (AI sorting moved threads
    // between tabs) still means "refresh".
    let mut waiting = false;
    loop {
        let next = match waiting {
            false => Some(events.recv().await),
            true => tokio::time::timeout(Duration::from_millis(100), events.recv())
                .await
                .ok(),
        };
        match next {
            Some(Ok(CoreEvent::MailUpdated { mut thread_ids })) => {
                changed.append(&mut thread_ids);
                waiting = true;
                continue;
            }
            // What was missed may have been updates.
            Some(Err(RecvError::Lagged(_))) => {
                waiting = true;
                continue;
            }
            Some(Err(RecvError::Closed)) => return,
            Some(Ok(other)) => {
                let (name, payload) = to_json(&other);
                emit(name, payload);
            }
            None => {}
        }
        if std::mem::take(&mut waiting) {
            changed.sort_unstable();
            changed.dedup();
            emit(
                "mail:updated",
                json!({ "threadIds": std::mem::take(&mut changed) }),
            );
        }
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[tokio::test(start_paused = true)]
    async fn a_burst_of_updates_becomes_one() {
        let (tx, rx) = tokio::sync::broadcast::channel(16);
        let heard: Arc<Mutex<Vec<(String, Value)>>> = Default::default();
        let log = heard.clone();
        let task = tokio::spawn(forward(rx, move |name, value| {
            log.lock().unwrap().push((name.into(), value))
        }));
        for ids in [vec![2, 1], vec![], vec![2]] {
            tx.send(CoreEvent::MailUpdated { thread_ids: ids }).unwrap();
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        tx.send(CoreEvent::NetworkState { online: true }).unwrap();
        drop(tx);
        task.await.unwrap();
        assert_eq!(
            *heard.lock().unwrap(),
            [
                ("mail:updated".to_owned(), json!({ "threadIds": [1, 2] })),
                ("network:state".to_owned(), json!({ "online": true })),
            ]
        );
    }
}
