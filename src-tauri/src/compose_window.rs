//! Pop-out compose windows. Each draft being written outside the main window
//! gets its own webview (`compose-<n>`) that loads the app in a compose-only
//! mode. The composer's state (draft id, reply source, fields) is handed over
//! through this module rather than the URL, so it never lands in history or
//! logs and can be any size.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Manager, State, WebviewUrl, WebviewWindowBuilder};

/// Label prefix of compose windows; capabilities/compose.json matches it.
const LABEL_PREFIX: &str = "compose-";
const WIDTH: f64 = 780.0;
const HEIGHT: f64 = 720.0;

#[derive(Default)]
pub(crate) struct ComposeHandoff {
    next: AtomicU64,
    /// Composer state per window label, taken once by that window on load.
    pending: Mutex<HashMap<String, serde_json::Value>>,
}

pub(crate) fn is_compose_window(label: &str) -> bool {
    label.starts_with(LABEL_PREFIX)
}

/// Open a window that shows only the composer, seeded with `composer` (the
/// frontend's ComposerState). Returns the new window's label.
#[tauri::command]
pub async fn open_compose_window(
    app: AppHandle,
    handoff: State<'_, ComposeHandoff>,
    composer: serde_json::Value,
    title: String,
) -> Result<String, String> {
    let n = handoff.next.fetch_add(1, Ordering::Relaxed) + 1;
    let label = format!("{LABEL_PREFIX}{n}");
    handoff
        .pending
        .lock()
        .unwrap()
        .insert(label.clone(), composer);

    // Over the middle of the main window (cascaded a little per window), so a
    // pop-out opens where the user was looking, not on another monitor.
    let mut builder = WebviewWindowBuilder::new(&app, &label, WebviewUrl::App("index.html".into()))
        .title(title)
        .inner_size(WIDTH, HEIGHT)
        .min_inner_size(520.0, 420.0)
        // Shown by the page once it has painted (no white flash), with a
        // failsafe below.
        .visible(false);
    match main_center(&app) {
        Some((x, y)) => {
            let step = ((n - 1) % 5) as f64 * 28.0;
            builder = builder.position(x - WIDTH / 2.0 + step, y - HEIGHT / 2.0 + step);
        }
        None => builder = builder.center(),
    }
    if let Err(e) = builder.build() {
        handoff.pending.lock().unwrap().remove(&label);
        tracing::warn!("opening compose window: {e}");
        return Err(e.to_string());
    }

    let handle = app.clone();
    let shown = label.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        if let Some(window) = handle.get_webview_window(&shown) {
            if !window.is_visible().unwrap_or(true) {
                tracing::warn!("compose window {shown} still hidden after 3s; forcing show");
                let _ = window.show();
                let _ = window.set_focus();
            }
        }
    });
    Ok(label)
}

/// The composer state handed to the calling compose window (once).
#[tauri::command]
pub fn take_compose_payload(
    window: tauri::WebviewWindow,
    handoff: State<'_, ComposeHandoff>,
) -> Option<serde_json::Value> {
    handoff.pending.lock().unwrap().remove(window.label())
}

/// Center of the main window in logical coordinates, if it is on screen.
fn main_center(app: &AppHandle) -> Option<(f64, f64)> {
    let main = app.get_webview_window("main")?;
    if !main.is_visible().unwrap_or(false) || main.is_minimized().unwrap_or(false) {
        return None;
    }
    let scale = main.scale_factor().ok()?;
    let pos = main.outer_position().ok()?.to_logical::<f64>(scale);
    let size = main.outer_size().ok()?.to_logical::<f64>(scale);
    Some((pos.x + size.width / 2.0, pos.y + size.height / 2.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compose_labels_are_recognized() {
        assert!(is_compose_window("compose-1"));
        assert!(!is_compose_window("main"));
        assert!(!is_compose_window("cinema-backdrop"));
    }
}
