//! Forwards CoreEvents to the frontend as Tauri events, coalescing
//! mail:updated bursts (100ms) so sync storms don't thrash the UI.

use comail_core::events::CoreEvent;
use serde_json::json;
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Emitter};
use tokio::sync::broadcast;

pub fn spawn_forwarder(app: AppHandle, mut rx: broadcast::Receiver<CoreEvent>) -> JoinHandle<()> {
    tauri::async_runtime::spawn(async move {
        let mut pending_updated: Vec<i64> = Vec::new();
        // Tracked separately from the id list: a MailUpdated with no thread ids
        // (e.g. after AI routing moves threads between tabs) still means "refresh".
        let mut update_pending = false;
        loop {
            let ev = if !update_pending {
                match rx.recv().await {
                    Ok(ev) => Some(ev),
                    // Dropped events may have included mail updates; refresh.
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        update_pending = true;
                        continue;
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            } else {
                // Debounce window for mail:updated coalescing.
                match tokio::time::timeout(std::time::Duration::from_millis(100), rx.recv()).await {
                    Ok(Ok(ev)) => Some(ev),
                    Ok(Err(broadcast::error::RecvError::Lagged(_))) => continue,
                    Ok(Err(broadcast::error::RecvError::Closed)) => break,
                    Err(_) => None, // window elapsed
                }
            };

            match ev {
                Some(CoreEvent::MailUpdated { mut thread_ids }) => {
                    pending_updated.append(&mut thread_ids);
                    update_pending = true;
                    continue;
                }
                Some(other) => emit(&app, other),
                None => {}
            }

            if update_pending {
                update_pending = false;
                pending_updated.sort_unstable();
                pending_updated.dedup();
                let ids = std::mem::take(&mut pending_updated);
                let _ = app.emit("mail:updated", json!({ "threadIds": ids }));
            }
        }
    })
}

fn emit(app: &AppHandle, ev: CoreEvent) {
    let (name, payload) = comail_api::events::to_json(&ev);
    let _ = app.emit(name, payload);
}
