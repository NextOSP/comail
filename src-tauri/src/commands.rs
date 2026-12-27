//! Thin Tauri command handlers: deserialize, call Core, serialize.

use crate::AppState;
use comail_core::assistant::{AssistantChat, AssistantChatDetail, AssistantStarted};
use comail_core::models::*;
use tauri::State;
use tauri_plugin_opener::OpenerExt;

type CmdResult<T> = Result<T, String>;

fn err(e: comail_core::error::CoreError) -> String {
    // JSON `{"code","message"}` so the frontend can localize by stable code
    // (see src/ipc/errors.ts). Falls back to the raw message when unmapped.
    e.to_ipc_json()
}

// ---------- accounts ----------

#[tauri::command]
pub async fn list_accounts(state: State<'_, AppState>) -> CmdResult<Vec<Account>> {
    state.core.list_accounts().await.map_err(err)
}

#[tauri::command]
pub async fn add_account_password(
    state: State<'_, AppState>,
    args: AddPasswordAccountArgs,
) -> CmdResult<Account> {
    state.core.add_account_password(args).await.map_err(err)
}

#[tauri::command]
pub async fn test_connection(
    state: State<'_, AppState>,
    args: AddPasswordAccountArgs,
) -> CmdResult<ConnectionTestResult> {
    Ok(state.core.test_connection(&args).await)
}

#[tauri::command]
pub async fn set_account_display_name(
    state: State<'_, AppState>,
    account_id: i64,
    name: String,
) -> CmdResult<Account> {
    state
        .core
        .set_account_display_name(account_id, &name)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn remove_account(state: State<'_, AppState>, account_id: i64) -> CmdResult<()> {
    state.core.remove_account(account_id).await.map_err(err)
}

#[tauri::command]
pub async fn start_oauth(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    provider: Provider,
    signup: Option<bool>,
) -> CmdResult<Account> {
    // The sign-in opens the system browser, which steals foreground. Whatever
    // the outcome, pull Comail back in front so the user isn't left staring at
    // the browser wondering where the app went.
    let opener = app.clone();
    let result = state
        .core
        .start_oauth(provider, signup.unwrap_or(false), move |url| {
            let _ = opener.opener().open_url(url, None::<String>);
        })
        .await
        .map_err(err);
    crate::show_main(&app);
    result
}

#[tauri::command]
pub async fn reauth_account(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    account_id: i64,
) -> CmdResult<Account> {
    let opener = app.clone();
    let result = state
        .core
        .reauth_account(account_id, move |url| {
            let _ = opener.opener().open_url(url, None::<String>);
        })
        .await
        .map_err(err);
    crate::show_main(&app);
    result
}

#[tauri::command]
pub async fn cancel_oauth(state: State<'_, AppState>) -> CmdResult<()> {
    state.core.cancel_oauth();
    Ok(())
}

// ---------- reading ----------

#[tauri::command]
pub async fn list_threads(
    state: State<'_, AppState>,
    view: View,
    split_id: Option<i64>,
    account_id: Option<i64>,
    label_id: Option<i64>,
    folder_id: Option<i64>,
    cursor: Option<i64>,
    limit: Option<i64>,
) -> CmdResult<ThreadPage> {
    state
        .core
        .list_threads(
            view,
            split_id,
            account_id,
            label_id,
            folder_id,
            cursor,
            limit.unwrap_or(50),
        )
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn get_thread(state: State<'_, AppState>, thread_id: i64) -> CmdResult<ThreadDetail> {
    state.core.get_thread(thread_id).await.map_err(err)
}

#[tauri::command]
pub async fn prepare_compose_source(
    state: State<'_, AppState>,
    message_id: i64,
    forward: bool,
) -> CmdResult<MessageDetail> {
    state
        .core
        .prepare_compose_source(message_id, forward)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn get_body(state: State<'_, AppState>, message_id: i64) -> CmdResult<MessageDetail> {
    state.core.get_body(message_id).await.map_err(err)
}

#[tauri::command]
pub async fn thread_unsubscribe_message(
    state: State<'_, AppState>,
    thread_id: i64,
) -> CmdResult<Option<i64>> {
    state
        .core
        .thread_unsubscribe_message(thread_id)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn sender_inbox_threads(
    state: State<'_, AppState>,
    message_id: i64,
) -> CmdResult<Vec<i64>> {
    state
        .core
        .sender_inbox_threads(message_id)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn unsubscribe_message(
    state: State<'_, AppState>,
    message_id: i64,
) -> CmdResult<UnsubscribeOutcome> {
    state
        .core
        .unsubscribe_message(message_id)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn list_subscriptions(
    state: State<'_, AppState>,
    account_id: Option<i64>,
) -> CmdResult<Vec<SubscriptionSender>> {
    state.core.list_subscriptions(account_id).await.map_err(err)
}

#[tauri::command]
pub async fn list_folders(
    state: State<'_, AppState>,
    account_id: Option<i64>,
) -> CmdResult<Vec<FolderInfo>> {
    state.core.list_folders(account_id).await.map_err(err)
}

#[tauri::command]
pub async fn create_archive_folder(
    state: State<'_, AppState>,
    account_id: i64,
    language: String,
) -> CmdResult<()> {
    state
        .core
        .create_archive_folder(account_id, language)
        .await
        .map_err(err)
}

// ---------- actions ----------

#[tauri::command]
pub async fn perform_action(
    state: State<'_, AppState>,
    args: PerformActionArgs,
) -> CmdResult<ActionResult> {
    state.core.perform_action(args).await.map_err(err)
}

#[tauri::command]
pub async fn undo_last(state: State<'_, AppState>) -> CmdResult<serde_json::Value> {
    let undone = state.core.undo_last().await.map_err(err)?;
    Ok(serde_json::json!({ "undone": undone }))
}

#[tauri::command]
pub async fn cancel_send(
    state: State<'_, AppState>,
    action_id: i64,
) -> CmdResult<serde_json::Value> {
    let cancelled = state.core.cancel_send(action_id).await.map_err(err)?;
    Ok(serde_json::json!({ "cancelled": cancelled }))
}

#[tauri::command]
pub async fn send_now(state: State<'_, AppState>, action_id: i64) -> CmdResult<serde_json::Value> {
    let sent = state.core.send_now(action_id).await.map_err(err)?;
    Ok(serde_json::json!({ "sent": sent }))
}

// ---------- compose ----------

#[tauri::command]
pub async fn save_draft(
    state: State<'_, AppState>,
    args: SaveDraftArgs,
) -> CmdResult<serde_json::Value> {
    let draft_id = state.core.save_draft(args).await.map_err(err)?;
    Ok(serde_json::json!({ "draftId": draft_id }))
}

#[tauri::command]
pub async fn get_draft(state: State<'_, AppState>, draft_id: i64) -> CmdResult<SaveDraftArgs> {
    state.core.get_draft(draft_id).await.map_err(err)
}

#[tauri::command]
pub async fn reopen_draft(state: State<'_, AppState>, draft_id: i64) -> CmdResult<SaveDraftArgs> {
    state.core.reopen_draft(draft_id).await.map_err(err)
}

#[tauri::command]
pub async fn delete_draft(state: State<'_, AppState>, draft_id: i64) -> CmdResult<()> {
    state.core.delete_draft(draft_id).await.map_err(err)
}

#[tauri::command]
pub async fn queue_send(
    state: State<'_, AppState>,
    args: QueueSendArgs,
) -> CmdResult<QueueSendResult> {
    state.core.queue_send(args).await.map_err(err)
}

/// Extracts the attachment to disk and returns its path (frontend opens it
/// with the opener plugin).
#[tauri::command]
pub async fn get_attachment(state: State<'_, AppState>, attachment_id: i64) -> CmdResult<String> {
    state.core.get_attachment(attachment_id).await.map_err(err)
}

/// Extract the attachment and open it in the OS default app. Opened from Rust
/// so the webview's opener scope (which doesn't cover the app data dir) never
/// sees an arbitrary path.
#[tauri::command]
pub async fn open_attachment(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    attachment_id: i64,
) -> CmdResult<()> {
    let path = state
        .core
        .get_attachment(attachment_id)
        .await
        .map_err(err)?;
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

/// The project's current notice (NOTIFICATION.md), or None when there is none.
#[tauri::command]
pub async fn fetch_notice() -> CmdResult<Option<String>> {
    comail_core::notice::fetch_notice_markdown()
        .await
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

/// Save (download) an attachment to a caller-chosen destination path.
#[tauri::command]
pub async fn save_attachment(
    state: State<'_, AppState>,
    attachment_id: i64,
    dest: String,
) -> CmdResult<()> {
    state
        .core
        .save_attachment(attachment_id, dest)
        .await
        .map_err(err)
}

/// Converts the attachment to a safe in-app preview payload (sanitized
/// HTML / text / cell grid / base64 media) without touching the disk.
#[tauri::command]
pub async fn preview_attachment(
    state: State<'_, AppState>,
    attachment_id: i64,
) -> CmdResult<comail_core::preview::AttachmentPreview> {
    state
        .core
        .preview_attachment(attachment_id)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn list_contacts(
    state: State<'_, AppState>,
    prefix: String,
    account_id: Option<i64>,
    limit: Option<i64>,
) -> CmdResult<Vec<Address>> {
    state
        .core
        .list_contacts(prefix, account_id, limit.unwrap_or(8))
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn suggest_contacts(
    state: State<'_, AppState>,
    query: String,
    account_id: Option<i64>,
    limit: Option<i64>,
) -> CmdResult<Vec<ContactSuggestion>> {
    state
        .core
        .suggest_contacts(query, account_id, limit.unwrap_or(4))
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn cancel_follow_up(state: State<'_, AppState>, thread_id: i64) -> CmdResult<()> {
    state.core.cancel_follow_up(thread_id).await.map_err(err)
}

#[tauri::command]
pub async fn last_sending_account(
    state: State<'_, AppState>,
    email: String,
) -> CmdResult<Option<i64>> {
    state.core.last_sending_account(email).await.map_err(err)
}

// ---------- calendar ----------

#[tauri::command]
pub async fn list_events(
    state: State<'_, AppState>,
    start_ms: i64,
    end_ms: i64,
) -> CmdResult<Vec<CalendarEvent>> {
    state.core.list_events(start_ms, end_ms).await.map_err(err)
}

#[tauri::command]
pub async fn events_for_message(
    state: State<'_, AppState>,
    message_id: i64,
) -> CmdResult<Vec<CalendarEvent>> {
    state.core.events_for_message(message_id).await.map_err(err)
}

#[tauri::command]
pub async fn create_event(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    args: CreateEventArgs,
) -> CmdResult<CalendarEvent> {
    state
        .core
        .create_event_with(args, Some(opener(app)))
        .await
        .map_err(err)
}

fn opener(app: tauri::AppHandle) -> comail_core::OpenUrl {
    Box::new(move |url| {
        let _ = app.opener().open_url(url, None::<String>);
    })
}

#[tauri::command]
pub async fn rsvp_event(
    state: State<'_, AppState>,
    args: RsvpEventArgs,
) -> CmdResult<CalendarEvent> {
    state.core.rsvp_event(args).await.map_err(err)
}

#[tauri::command]
pub async fn update_event(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    args: UpdateEventArgs,
) -> CmdResult<CalendarEvent> {
    state
        .core
        .update_event_with(args, Some(opener(app)))
        .await
        .map_err(err)
}

/// Returns why the event's Zoom meeting couldn't be deleted, if it couldn't.
#[tauri::command]
pub async fn delete_event(
    state: State<'_, AppState>,
    event_id: i64,
    notify: Option<bool>,
) -> CmdResult<Option<String>> {
    state
        .core
        .delete_event(event_id, notify.unwrap_or(true))
        .await
        .map_err(err)
}

// ---------- caldav ----------

#[tauri::command]
pub async fn connect_calendar(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    args: ConnectCalendarArgs,
) -> CmdResult<Vec<Calendar>> {
    if args.kind == "google" {
        let account_id = args.account_id;
        state
            .core
            .connect_google_calendar(account_id, move |url| {
                let _ = app.opener().open_url(url, None::<String>);
            })
            .await
            .map_err(err)
    } else if args.kind == "microsoft" {
        let account_id = args.account_id;
        state
            .core
            .connect_microsoft_calendar(account_id, move |url| {
                let _ = app.opener().open_url(url, None::<String>);
            })
            .await
            .map_err(err)
    } else {
        state.core.connect_calendar(args).await.map_err(err)
    }
}

/// Whether colleagues' photos load for a Microsoft account: "on", "off" or
/// "unavailable".
#[tauri::command]
pub async fn org_photos_status(state: State<'_, AppState>, account_id: i64) -> CmdResult<String> {
    state.core.org_photos_status(account_id).await.map_err(err)
}

/// Let comail read colleagues' photos from the organization directory (asks
/// in the browser).
#[tauri::command]
pub async fn allow_org_photos(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    account_id: i64,
) -> CmdResult<()> {
    state
        .core
        .allow_org_photos(account_id, move |url| {
            let _ = app.opener().open_url(url, None::<String>);
        })
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn zoom_status(state: State<'_, AppState>) -> CmdResult<ZoomStatus> {
    state.core.zoom_status().await.map_err(err)
}

/// Sign in to Zoom in the browser.
#[tauri::command]
pub async fn connect_zoom(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
) -> CmdResult<ZoomStatus> {
    let result = state
        .core
        .connect_zoom(opener(app.clone()))
        .await
        .map_err(err);
    crate::show_main(&app);
    result
}

#[tauri::command]
pub async fn disconnect_zoom(state: State<'_, AppState>) -> CmdResult<ZoomStatus> {
    state.core.disconnect_zoom().await.map_err(err)
}

#[tauri::command]
pub async fn disconnect_calendar(state: State<'_, AppState>, account_id: i64) -> CmdResult<()> {
    state
        .core
        .disconnect_calendar(account_id)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn list_calendars(
    state: State<'_, AppState>,
    account_id: Option<i64>,
) -> CmdResult<Vec<Calendar>> {
    state.core.list_calendars(account_id).await.map_err(err)
}

#[tauri::command]
pub async fn set_calendar_enabled(
    state: State<'_, AppState>,
    calendar_id: i64,
    enabled: bool,
) -> CmdResult<()> {
    state
        .core
        .set_calendar_enabled(calendar_id, enabled)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn set_calendar_color(
    state: State<'_, AppState>,
    calendar_id: i64,
    color: Option<String>,
) -> CmdResult<()> {
    state
        .core
        .set_calendar_color(calendar_id, color)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn set_default_calendar(state: State<'_, AppState>, calendar_id: i64) -> CmdResult<()> {
    state
        .core
        .set_default_calendar(calendar_id)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn calendar_sync_now(
    state: State<'_, AppState>,
    account_id: Option<i64>,
) -> CmdResult<()> {
    state.core.calendar_sync_now(account_id).await.map_err(err)
}

// ---------- carddav (read-only contacts) ----------

#[tauri::command]
pub async fn connect_contacts(
    state: State<'_, AppState>,
    args: ConnectContactsArgs,
) -> CmdResult<ContactServer> {
    state.core.connect_contacts(args).await.map_err(err)
}

#[tauri::command]
pub async fn disconnect_contacts(state: State<'_, AppState>, account_id: i64) -> CmdResult<()> {
    state
        .core
        .disconnect_contacts(account_id)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn list_contact_servers(state: State<'_, AppState>) -> CmdResult<Vec<ContactServer>> {
    state.core.list_contact_servers().await.map_err(err)
}

#[tauri::command]
pub async fn set_address_book_enabled(
    state: State<'_, AppState>,
    address_book_id: i64,
    enabled: bool,
) -> CmdResult<()> {
    state
        .core
        .set_address_book_enabled(address_book_id, enabled)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn contacts_sync_now(
    state: State<'_, AppState>,
    account_id: Option<i64>,
) -> CmdResult<()> {
    state.core.contacts_sync_now(account_id).await;
    Ok(())
}

#[tauri::command]
pub async fn get_contact_card(
    state: State<'_, AppState>,
    email: String,
) -> CmdResult<Option<ContactCard>> {
    state.core.get_contact_card(email).await.map_err(err)
}

#[tauri::command]
pub async fn list_calendar_logins(state: State<'_, AppState>) -> CmdResult<Vec<CalendarLogin>> {
    state.core.list_calendar_logins().await.map_err(err)
}

/// The frontend reports its startup show (first-run intro) is done - or that
/// there is none - releasing the deferred account sync (and with it the first
/// OS keyring access) in comail-core.
#[tauri::command]
pub fn ui_ready(state: State<'_, AppState>) {
    state.core.notify_ui_ready();
}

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

// ---------- AI ----------

#[tauri::command]
pub async fn ai_status(state: State<'_, AppState>) -> CmdResult<AiStatus> {
    state.core.ai_status().await.map_err(err)
}

/// Newest one-time code from mail received in the last `max_age_minutes`.
#[tauri::command]
pub async fn latest_verification_code(
    state: State<'_, AppState>,
    max_age_minutes: Option<i64>,
) -> CmdResult<Option<VerificationCode>> {
    state
        .core
        .latest_verification_code(max_age_minutes.unwrap_or(30))
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn set_ai_key(state: State<'_, AppState>, api_key: String) -> CmdResult<()> {
    state.core.set_ai_key(api_key).await.map_err(err)
}

#[tauri::command]
pub async fn set_decision_key(
    state: State<'_, AppState>,
    provider: String,
    api_key: String,
) -> CmdResult<()> {
    state
        .core
        .set_decision_key(provider, api_key)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn test_decision_provider(
    state: State<'_, AppState>,
) -> CmdResult<Vec<DecisionTestResult>> {
    state.core.test_decision_provider().await.map_err(err)
}

#[tauri::command]
pub async fn create_category(
    state: State<'_, AppState>,
    name: String,
    color: String,
    description: String,
) -> CmdResult<Label> {
    state
        .core
        .create_category(name, color, description)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn ai_list_models(state: State<'_, AppState>) -> CmdResult<Vec<String>> {
    state.core.ai_list_models().await.map_err(err)
}

#[tauri::command]
pub async fn ai_usage_stats(state: State<'_, AppState>) -> CmdResult<AiUsageStats> {
    state.core.ai_usage_stats().await.map_err(err)
}

#[tauri::command]
pub async fn email_stats(state: State<'_, AppState>) -> CmdResult<EmailStats> {
    state.core.email_stats().await.map_err(err)
}

#[tauri::command]
pub async fn set_rule_webhook_token(
    state: State<'_, AppState>,
    rule_id: String,
    token: String,
) -> CmdResult<()> {
    state
        .core
        .set_rule_webhook_token(rule_id, token)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn test_rule_webhook(
    state: State<'_, AppState>,
    rule_id: String,
    rule_name: String,
    url: String,
    token: String,
    use_saved_token: bool,
) -> CmdResult<WebhookTestResult> {
    state
        .core
        .test_rule_webhook(rule_id, rule_name, url, token, use_saved_token)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn has_rule_webhook_token(
    state: State<'_, AppState>,
    rule_id: String,
) -> CmdResult<bool> {
    state
        .core
        .has_rule_webhook_token(rule_id)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn ai_plan_automation(
    state: State<'_, AppState>,
    prompt: String,
) -> CmdResult<AiAutomationPlan> {
    state.core.ai_plan_automation(prompt).await.map_err(err)
}

#[tauri::command]
pub async fn ai_command(state: State<'_, AppState>, query: String) -> CmdResult<AiIntent> {
    state.core.ai_command(query).await.map_err(err)
}

#[tauri::command]
pub async fn ai_search_filter(
    state: State<'_, AppState>,
    request: String,
    history: Option<Vec<comail_core::ai::search_filter::FilterTurn>>,
    account_id: Option<i64>,
) -> CmdResult<comail_core::ai::search_filter::SearchFilter> {
    state
        .core
        .ai_search_filter(request, history.unwrap_or_default(), account_id)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn ai_summarize(
    state: State<'_, AppState>,
    thread_id: i64,
) -> CmdResult<AiThreadSummary> {
    state.core.ai_summarize(thread_id).await.map_err(err)
}

#[tauri::command]
pub async fn ai_quick_replies(
    state: State<'_, AppState>,
    thread_id: i64,
) -> CmdResult<Vec<String>> {
    state.core.ai_quick_replies(thread_id).await.map_err(err)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn ai_draft(
    state: State<'_, AppState>,
    thread_id: Option<i64>,
    reply_to_message_id: Option<i64>,
    instruction: String,
    current_draft: Option<String>,
    sender_name: Option<String>,
    voice: Option<bool>,
    has_signature: Option<bool>,
    tone: Option<String>,
    length: Option<String>,
    request_id: Option<String>,
) -> CmdResult<String> {
    state
        .core
        .ai_draft(
            thread_id,
            reply_to_message_id,
            instruction,
            current_draft.unwrap_or_default(),
            sender_name.unwrap_or_default(),
            voice,
            has_signature.unwrap_or(false),
            tone,
            length,
            request_id,
        )
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn ai_translate(
    state: State<'_, AppState>,
    text: String,
    target: String,
    target_name: String,
    source: Option<String>,
    request_id: Option<String>,
) -> CmdResult<AiTranslation> {
    state
        .core
        .ai_translate(text, target, target_name, source, request_id)
        .await
        .map_err(err)
}

#[tauri::command]
pub fn detect_language(state: State<'_, AppState>, text: String) -> Option<DetectedLanguage> {
    state.core.detect_language(&text)
}

#[tauri::command]
pub async fn ai_draft_actions(
    state: State<'_, AppState>,
    thread_id: Option<i64>,
    draft: String,
) -> CmdResult<Vec<comail_core::models::AiDraftAction>> {
    state
        .core
        .ai_draft_actions(thread_id, draft)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn ai_proofread(state: State<'_, AppState>, body: String) -> CmdResult<String> {
    state.core.ai_proofread(body).await.map_err(err)
}

#[tauri::command]
pub async fn ai_signature(
    state: State<'_, AppState>,
    name: String,
    email: String,
) -> CmdResult<String> {
    state.core.ai_signature(name, email).await.map_err(err)
}

#[tauri::command]
pub async fn ai_learn_voice(state: State<'_, AppState>) -> CmdResult<String> {
    state.core.ai_learn_voice().await.map_err(err)
}

// ---------- assistant chat ----------

#[tauri::command]
pub async fn assistant_send(
    state: State<'_, AppState>,
    chat_id: Option<String>,
    text: String,
    account_id: Option<i64>,
) -> CmdResult<AssistantStarted> {
    state
        .core
        .assistant_send(chat_id, text, account_id)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn assistant_stop(state: State<'_, AppState>, turn_id: String) -> CmdResult<()> {
    state.core.assistant_stop(turn_id).await.map_err(err)
}

#[tauri::command]
pub async fn assistant_decide(
    state: State<'_, AppState>,
    turn_id: String,
    step_id: String,
    approve: bool,
    note: Option<String>,
) -> CmdResult<()> {
    state
        .core
        .assistant_decide(turn_id, step_id, approve, note)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn assistant_list(state: State<'_, AppState>) -> CmdResult<Vec<AssistantChat>> {
    state.core.assistant_list().await.map_err(err)
}

#[tauri::command]
pub async fn assistant_get(
    state: State<'_, AppState>,
    chat_id: String,
) -> CmdResult<AssistantChatDetail> {
    state.core.assistant_get(chat_id).await.map_err(err)
}

#[tauri::command]
pub async fn assistant_rename(
    state: State<'_, AppState>,
    chat_id: String,
    title: String,
) -> CmdResult<()> {
    state
        .core
        .assistant_rename(chat_id, title)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn assistant_delete(state: State<'_, AppState>, chat_id: String) -> CmdResult<()> {
    state.core.assistant_delete(chat_id).await.map_err(err)
}

// ---------- semantic search / RAG index ----------

#[tauri::command]
pub async fn embedding_status(state: State<'_, AppState>) -> CmdResult<EmbeddingStatus> {
    state.core.embedding_status().await.map_err(err)
}

#[tauri::command]
pub async fn semantic_reindex(state: State<'_, AppState>) -> CmdResult<i64> {
    state.core.semantic_reindex().await.map_err(err)
}

// ---------- search ----------

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchArgs {
    pub query: String,
    pub account_id: Option<i64>,
    pub limit: Option<i64>,
}

#[tauri::command]
pub async fn search(
    state: State<'_, AppState>,
    args: SearchArgs,
) -> CmdResult<comail_core::db::repo::search::SearchResults> {
    state
        .core
        .search(args.query, args.account_id, args.limit.unwrap_or(50))
        .await
        .map_err(err)
}

/// The live "what will this search do" summary behind the search box.
#[tauri::command]
pub async fn explain_search(
    state: State<'_, AppState>,
    query: String,
) -> CmdResult<comail_core::search::SearchExplain> {
    state.core.explain_search(query).await.map_err(err)
}

/// Remember a thread opened from search results (local ranking feedback).
#[tauri::command]
pub async fn record_search_open(
    state: State<'_, AppState>,
    query: String,
    thread_id: i64,
) -> CmdResult<()> {
    state
        .core
        .record_search_open(query, thread_id)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn clear_search_history(state: State<'_, AppState>) -> CmdResult<()> {
    state.core.clear_search_history().await.map_err(err)
}

/// Fire-and-forget: pre-compute the query embedding while the user types so
/// the search issued when they pause hits the cache.
#[tauri::command]
pub async fn warm_search_embedding(state: State<'_, AppState>, query: String) -> CmdResult<()> {
    state.core.warm_query_embedding(query).await;
    Ok(())
}

// ---------- snippets ----------

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnippetInput {
    pub id: Option<i64>,
    pub name: String,
    pub shortcut: Option<String>,
    pub subject: Option<String>,
    pub body_text: String,
}

#[tauri::command]
pub async fn list_snippets(state: State<'_, AppState>) -> CmdResult<Vec<Snippet>> {
    state.core.list_snippets().await.map_err(err)
}

#[tauri::command]
pub async fn save_snippet(state: State<'_, AppState>, snippet: SnippetInput) -> CmdResult<Snippet> {
    state
        .core
        .save_snippet(
            snippet.id,
            snippet.name,
            snippet.shortcut,
            snippet.subject,
            snippet.body_text,
        )
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn delete_snippet(state: State<'_, AppState>, snippet_id: i64) -> CmdResult<()> {
    state.core.delete_snippet(snippet_id).await.map_err(err)
}

#[tauri::command]
pub async fn use_snippet(state: State<'_, AppState>, snippet_id: i64) -> CmdResult<()> {
    state.core.use_snippet(snippet_id).await.map_err(err)
}

// ---------- splits ----------

#[derive(serde::Deserialize)]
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

#[tauri::command]
pub async fn list_splits(state: State<'_, AppState>) -> CmdResult<Vec<SplitRule>> {
    state.core.list_splits().await.map_err(err)
}

#[tauri::command]
pub async fn save_split(
    state: State<'_, AppState>,
    split: SplitInput,
    apply_existing: Option<bool>,
    expected: Option<SplitRule>,
) -> CmdResult<SplitRule> {
    state
        .core
        .save_split_if_current(
            split.id,
            split.name,
            split.position,
            split.query,
            split.condition,
            split.target,
            split.ai,
            split.count_all,
            apply_existing.unwrap_or(true),
            expected,
        )
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn set_split_color(
    state: State<'_, AppState>,
    split_id: i64,
    color: Option<String>,
) -> CmdResult<()> {
    state
        .core
        .set_split_color(split_id, color)
        .await
        .map_err(err)
}

/// `apply_existing` (default true) also re-sorts inbox threads the change
/// affects; false applies the rule to future mail only.
#[tauri::command]
pub async fn delete_split(
    state: State<'_, AppState>,
    split_id: i64,
    apply_existing: Option<bool>,
    expected: Option<SplitRule>,
) -> CmdResult<()> {
    state
        .core
        .delete_split_if_current(split_id, apply_existing.unwrap_or(true), expected)
        .await
        .map_err(err)
}

/// How many inbox threads a pending save/delete/reorder would move.
#[tauri::command]
pub async fn preview_rule_change(
    state: State<'_, AppState>,
    change: comail_core::route::reroute::RuleChange,
) -> CmdResult<comail_core::route::reroute::RuleChangeImpact> {
    state.core.preview_rule_change(change).await.map_err(err)
}

#[tauri::command]
pub async fn find_matching_split(
    state: State<'_, AppState>,
    thread_id: i64,
) -> CmdResult<Option<SplitRule>> {
    state.core.find_matching_split(thread_id).await.map_err(err)
}

/// Move threads into an inbox tab by hand (#227).
#[tauri::command]
pub async fn move_to_tab(
    state: State<'_, AppState>,
    thread_ids: Vec<i64>,
    tab: String,
) -> CmdResult<()> {
    state.core.move_to_tab(thread_ids, tab).await.map_err(err)
}

/// Why a thread is in its tab, with a trace of each split rule tried.
#[tauri::command]
pub async fn explain_route(
    state: State<'_, AppState>,
    thread_id: i64,
) -> CmdResult<comail_core::route::RouteExplanation> {
    state.core.explain_route(thread_id).await.map_err(err)
}

/// Dry-run a draft split condition against recent mail.
#[tauri::command]
pub async fn preview_split_condition(
    state: State<'_, AppState>,
    condition: RuleCondition,
    limit: Option<usize>,
) -> CmdResult<comail_core::route::decide::ConditionPreview> {
    state
        .core
        .preview_split_condition(condition, limit.unwrap_or(5))
        .await
        .map_err(err)
}

/// One reorderable tab: `kind` is `"split"` or `"label"`, `id` its row id.
#[derive(serde::Deserialize)]
pub struct TabRef {
    pub kind: String,
    pub id: i64,
}

/// Persist the shared top-to-bottom order of custom splits and auto-label tabs.
#[tauri::command]
pub async fn reorder_tabs(
    state: State<'_, AppState>,
    order: Vec<TabRef>,
    apply_existing: Option<bool>,
) -> CmdResult<()> {
    let order = order.into_iter().map(|t| (t.kind, t.id)).collect();
    state
        .core
        .reorder_tabs(order, apply_existing.unwrap_or(true))
        .await
        .map_err(err)
}

// ---------- labels ----------

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelInput {
    pub id: Option<i64>,
    pub name: String,
    pub color: String,
    pub position: i64,
}

#[tauri::command]
pub async fn list_labels(state: State<'_, AppState>) -> CmdResult<Vec<Label>> {
    state.core.list_labels().await.map_err(err)
}

#[tauri::command]
pub async fn save_label(state: State<'_, AppState>, label: LabelInput) -> CmdResult<Label> {
    state
        .core
        .save_label(label.id, label.name, label.color, label.position)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn delete_label(state: State<'_, AppState>, label_id: i64) -> CmdResult<()> {
    state.core.delete_label(label_id).await.map_err(err)
}

#[tauri::command]
pub async fn restore_auto_labels(state: State<'_, AppState>) -> CmdResult<i64> {
    state.core.restore_auto_labels().await.map_err(err)
}

// ---------- sync / settings ----------

#[tauri::command]
pub async fn sync_now(state: State<'_, AppState>, account_id: Option<i64>) -> CmdResult<()> {
    state.core.sync_now(account_id).await.map_err(err)
}

#[tauri::command]
pub async fn get_sync_status(state: State<'_, AppState>) -> CmdResult<Vec<SyncStatus>> {
    state.core.get_sync_status().await.map_err(err)
}

#[tauri::command]
pub async fn relabel_auto(state: State<'_, AppState>) -> CmdResult<i64> {
    state.core.relabel_auto().await.map_err(err)
}

#[tauri::command]
pub async fn reroute_all(state: State<'_, AppState>) -> CmdResult<i64> {
    state.core.reroute_all().await.map_err(err)
}

#[tauri::command]
pub async fn unread_counts(
    state: State<'_, AppState>,
    account_id: Option<i64>,
) -> CmdResult<UnreadCounts> {
    state.core.unread_counts(account_id).await.map_err(err)
}

#[tauri::command]
pub async fn tab_totals(
    state: State<'_, AppState>,
    account_id: Option<i64>,
) -> CmdResult<TabTotals> {
    state.core.tab_totals(account_id).await.map_err(err)
}

#[tauri::command]
pub async fn sender_avatar(state: State<'_, AppState>, email: String) -> CmdResult<Option<String>> {
    Ok(state.core.sender_avatar(&email).await)
}

#[tauri::command]
pub async fn get_settings(state: State<'_, AppState>) -> CmdResult<Settings> {
    state.core.get_settings().await.map_err(err)
}

#[tauri::command]
pub async fn set_settings(state: State<'_, AppState>, settings: Settings) -> CmdResult<()> {
    state.core.set_settings(settings).await.map_err(err)
}

/// Open the system print dialog for the calling window (#203). The frontend
/// has already put the page to print in place; WKWebView ignores
/// `window.print()`, so it goes through the native webview on every platform.
#[tauri::command]
pub async fn print_page(webview: tauri::Webview) -> CmdResult<()> {
    webview.print().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn export_settings(
    state: State<'_, AppState>,
    kind: String,
    include_secrets: bool,
    password: Option<String>,
    path: String,
    local: Option<serde_json::Map<String, serde_json::Value>>,
) -> CmdResult<()> {
    state
        .core
        .export_settings(
            kind,
            include_secrets,
            password,
            path,
            local.unwrap_or_default(),
        )
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn inspect_settings_file(
    state: State<'_, AppState>,
    path: String,
    password: Option<String>,
) -> CmdResult<comail_core::settings_transfer::FileInfo> {
    state
        .core
        .inspect_settings_file(path, password)
        .await
        .map_err(err)
}

#[tauri::command]
pub async fn import_settings(
    state: State<'_, AppState>,
    path: String,
    password: Option<String>,
    include_secrets: bool,
) -> CmdResult<comail_core::settings_transfer::ImportSummary> {
    state
        .core
        .import_settings(path, password, include_secrets)
        .await
        .map_err(err)
}

// ---------- MCP (AI clients) ----------

#[tauri::command]
pub async fn mcp_status(state: State<'_, AppState>) -> CmdResult<comail_core::mcp::McpStatus> {
    state.core.mcp_status().await.map_err(err)
}

#[tauri::command]
pub async fn mcp_get_token(state: State<'_, AppState>) -> CmdResult<String> {
    state.core.mcp_token().await.map_err(err)
}

#[tauri::command]
pub async fn mcp_regenerate_token(state: State<'_, AppState>) -> CmdResult<String> {
    state.core.mcp_regenerate_token().await.map_err(err)
}

#[tauri::command]
pub async fn mcp_activity(state: State<'_, AppState>) -> CmdResult<Vec<comail_core::mcp::McpCall>> {
    Ok(state.core.mcp_activity())
}

#[tauri::command]
pub async fn mcp_list_clients(
    state: State<'_, AppState>,
) -> CmdResult<Vec<comail_core::mcp::clients::ClientInfo>> {
    state.core.mcp_list_clients().await.map_err(err)
}

#[tauri::command]
pub async fn mcp_client_snippet(state: State<'_, AppState>, id: String) -> CmdResult<String> {
    state.core.mcp_client_snippet(id).await.map_err(err)
}

/// Add comail to an AI client. Deep-link installs (Cursor, VS Code, LM Studio)
/// are opened here: the core is Tauri-free, and opening from Rust isn't bound
/// by the webview's opener URL scope.
#[tauri::command]
pub async fn mcp_install_client(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> CmdResult<comail_core::mcp::clients::InstallResult> {
    let result = state.core.mcp_install_client(id).await.map_err(err)?;
    if let Some(url) = &result.open_url {
        app.opener()
            .open_url(url, None::<String>)
            .map_err(|e| err(comail_core::error::CoreError::Other(e.to_string())))?;
    }
    Ok(result)
}
