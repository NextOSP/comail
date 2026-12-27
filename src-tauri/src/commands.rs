//! Commands only the desktop app has: windows, tray, files, data folder.
//! Everything that just needs the core lives in `comail-api`.

use crate::AppState;
use tauri::State;
use tauri_plugin_opener::OpenerExt;

type CmdResult<T> = Result<T, String>;

fn err(e: comail_core::error::CoreError) -> String {
    // JSON `{"code","message"}` so the frontend can localize by stable code
    // (see src/ipc/errors.ts). Falls back to the raw message when unmapped.
    e.to_ipc_json()
}

// ---------- compose ----------

/// Extract the attachment and open it in the OS default app. Opened from Rust
/// so the webview's opener scope (which doesn't cover the app data dir) never
/// sees an arbitrary path.
#[tauri::command]
pub async fn open_attachment(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    attachment_id: i64,
) -> CmdResult<()> {
    // Through the session: the file may still be on the person's server.
    let path = state
        .session
        .dispatch(
            "get_attachment",
            &serde_json::json!({ "attachmentId": attachment_id }),
            Box::new(|_| {}),
        )
        .await?;
    let path: String = serde_json::from_str(&path).map_err(|e| err(e.into()))?;
    // One click on a mail attachment must never run a program or follow a
    // link file; the user can save it and open it deliberately.
    if comail_core::quarantine::runs_code(std::path::Path::new(&path)) {
        return Err(err(comail_core::error::CoreError::Other(
            "This file type can run code, so it can't be opened from an email. Save it to open it yourself.".into(),
        )
        .localized("blocked_file_type")));
    }
    app.opener()
        .open_path(path, None::<String>)
        .map_err(|e| err(comail_core::error::CoreError::Other(e.to_string())))
}

/// Reveal the folder holding `comail.log` (see `init_logging`) in the OS file
/// manager. Creates it first so the command works even before anything has been
/// logged.
#[tauri::command]
pub fn open_logs_dir(app: tauri::AppHandle) -> CmdResult<()> {
    let dir = comail_core::config::Paths::default_dirs()
        .data_dir
        .join("logs");
    std::fs::create_dir_all(&dir).map_err(|e| err(e.into()))?;
    app.opener()
        .open_path(dir.to_string_lossy(), None::<String>)
        .map_err(|e| err(comail_core::error::CoreError::Other(e.to_string())))
}

// ---------- data folder ----------

use comail_core::data_location::{self, LocationReport, TargetCheck};

/// Where this launch keeps its data, plus anything to tell the user about it.
/// The startup move itself runs before Tauri starts (see `lib.rs::run`).
pub struct DataLocationState(std::sync::Mutex<LocationReport>);

impl DataLocationState {
    pub fn new(report: LocationReport) -> Self {
        Self(std::sync::Mutex::new(report))
    }

    fn get(&self) -> LocationReport {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn update(&self, f: impl FnOnce(&mut LocationReport)) -> LocationReport {
        let mut report = self.0.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut report);
        report.clone()
    }
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> comail_core::error::Result<T> + Send + 'static,
) -> CmdResult<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| err(comail_core::error::CoreError::Other(e.to_string())))?
        .map_err(err)
}

#[tauri::command]
pub fn data_location_status(state: State<'_, DataLocationState>) -> LocationReport {
    state.get()
}

/// Bytes of comail data in the folder in use (walks the folder).
#[tauri::command]
pub async fn data_location_usage(state: State<'_, DataLocationState>) -> CmdResult<u64> {
    let dir = state.get().data_dir;
    blocking(move || Ok(data_location::data_usage(&dir).bytes)).await
}

/// Validate a destination (`None` = the default folder) without changing anything.
#[tauri::command]
pub async fn data_location_check(
    state: State<'_, DataLocationState>,
    path: Option<String>,
) -> CmdResult<TargetCheck> {
    let report = state.get();
    blocking(move || {
        data_location::check_target(
            &report.default_dir,
            &report.data_dir,
            path.as_deref().map(std::path::Path::new),
        )
        .map_err(Into::into)
    })
    .await
}

/// Record a move for the next launch; the frontend then restarts the app.
#[tauri::command]
pub async fn data_location_schedule(
    state: State<'_, DataLocationState>,
    path: Option<String>,
    delete_old: bool,
) -> CmdResult<LocationReport> {
    let report = state.get();
    let pending = blocking(move || {
        data_location::schedule_move(
            &report,
            path.as_deref().map(std::path::Path::new),
            delete_old,
        )
    })
    .await?;
    Ok(state.update(|r| r.pending_move = Some(pending)))
}

#[tauri::command]
pub fn data_location_cancel(state: State<'_, DataLocationState>) -> CmdResult<LocationReport> {
    data_location::cancel_move(&state.get().default_dir).map_err(err)?;
    Ok(state.update(|r| r.pending_move = None))
}

/// After a fallback to the default folder, stop pointing at the unavailable
/// custom folder. Nothing is copied or deleted.
#[tauri::command]
pub fn data_location_forget(state: State<'_, DataLocationState>) -> CmdResult<LocationReport> {
    let report = state.get();
    if !report.fell_back() {
        return Err(err(comail_core::error::CoreError::Other(
            "the data folder is available".into(),
        )));
    }
    data_location::forget_custom(&report.default_dir).map_err(err)?;
    Ok(state.update(|r| {
        r.configured_dir = None;
        r.pending_move = None;
        r.notice = None;
    }))
}

/// Reveal the data folder in use in the OS file manager.
#[tauri::command]
pub fn open_data_dir(app: tauri::AppHandle, state: State<'_, DataLocationState>) -> CmdResult<()> {
    let dir = state.get().data_dir;
    app.opener()
        .open_path(dir.to_string_lossy(), None::<String>)
        .map_err(|e| err(comail_core::error::CoreError::Other(e.to_string())))
}

/// Bring the main window forward, re-showing it if it was hidden to the tray.
/// Called when the user clicks a desktop notification so the app actually opens.
#[tauri::command]
pub fn focus_main_window(app: tauri::AppHandle) {
    crate::show_main(&app);
}

/// Whether the frontend should leave the main window hidden instead of
/// revealing it once the UI is up: it was closed to the tray, or comail
/// launched minimized at sign-in.
#[tauri::command]
pub fn main_window_stays_hidden(app: tauri::AppHandle) -> bool {
    crate::main_window::stays_hidden(&app)
}

/// Whether comail is registered to start when the user signs in.
#[tauri::command]
pub fn autostart_enabled(app: tauri::AppHandle) -> CmdResult<bool> {
    use tauri_plugin_autostart::ManagerExt;
    app.autolaunch().is_enabled().map_err(|e| e.to_string())
}

/// Register or remove the sign-in login item. Returns the resulting state.
#[tauri::command]
pub fn set_autostart(app: tauri::AppHandle, enabled: bool) -> CmdResult<bool> {
    use tauri_plugin_autostart::ManagerExt;
    let manager = app.autolaunch();
    let result = if enabled {
        manager.enable()
    } else {
        manager.disable()
    };
    if let Err(e) = result {
        tracing::warn!(
            "autostart: could not turn it {}: {e}",
            if enabled { "on" } else { "off" }
        );
        return Err(e.to_string());
    }
    manager.is_enabled().map_err(|e| e.to_string())
}

/// Show the unread count on the tray icon (drawn on Windows and Linux) and in
/// its tooltip; 0 restores the plain icon. The tooltip comes localized from
/// the frontend.
#[tauri::command]
pub fn set_tray_unread(app: tauri::AppHandle, count: u32, tooltip: String) {
    crate::tray_badge::update(&app, count, tooltip);
}

// ---------- carddav (read-only contacts) ----------

/// Fade and close the intro's cinema-backdrop window. Everything runs from
/// Rust - the fade is eval'd straight into the backdrop webview and the close
/// is a window-manager call - so no webview capability or global-API wiring
/// can break the teardown. `fade_ms` starts the black sheet's fade right
/// away; `delay_ms` is how long to wait before closing the window.
#[tauri::command]
pub async fn cinema_close(app: tauri::AppHandle, delay_ms: Option<u64>, fade_ms: Option<u64>) {
    use tauri::Manager;
    tracing::info!("cinema_close: fade={fade_ms:?}ms delay={delay_ms:?}ms");
    let Some(backdrop) = app.get_webview_window("cinema-backdrop") else {
        tracing::info!("cinema_close: backdrop window already gone");
        return;
    };
    if let Some(fade) = fade_ms {
        let js = format!(
            "(function(){{var s=document.getElementById('sheet');\
             if(s){{s.style.transition='opacity {fade}ms ease';s.style.opacity='0';}}}})();"
        );
        if let Err(e) = backdrop.eval(&js) {
            tracing::warn!("fading cinema backdrop: {e}");
        }
    }
    if let Some(ms) = delay_ms {
        tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
    }
    if let Err(e) = backdrop.close() {
        tracing::warn!("closing cinema backdrop: {e}");
    }
}

// ---------- sync / settings ----------

/// Open the system print dialog for the calling window (#203). The frontend
/// has already put the page to print in place; WKWebView ignores
/// `window.print()`, so it goes through the native webview on every platform.
#[tauri::command]
pub async fn print_page(webview: tauri::Webview) -> CmdResult<()> {
    webview.print().map_err(|e| e.to_string())
}

// ---------- MCP (AI clients) ----------

/// Add comail to an AI client. Deep-link installs (Cursor, VS Code, LM Studio)
/// are opened here: the core is Tauri-free, and opening from Rust isn't bound
/// by the webview's opener URL scope.
#[tauri::command]
pub async fn mcp_install_client(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> CmdResult<comail_core::mcp::clients::InstallResult> {
    let result = state
        .session
        .core()
        .mcp_install_client(id)
        .await
        .map_err(err)?;
    if let Some(url) = &result.open_url {
        app.opener()
            .open_url(url, None::<String>)
            .map_err(|e| err(comail_core::error::CoreError::Other(e.to_string())))?;
    }
    Ok(result)
}
