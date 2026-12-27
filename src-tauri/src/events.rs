//! Forwards the engine's events to the interface.

use comail_core::events::CoreEvent;
use tauri::async_runtime::JoinHandle;
use tauri::{AppHandle, Emitter};
use tokio::sync::broadcast;

pub fn spawn_forwarder(app: AppHandle, rx: broadcast::Receiver<CoreEvent>) -> JoinHandle<()> {
    tauri::async_runtime::spawn(comail_api::events::forward(rx, move |name, payload| {
        let _ = app.emit(name, payload);
    }))
}
