mod apple_intents;
#[cfg(target_os = "macos")]
mod bundle_name;
mod commands;
mod compose_window;
mod events;
mod main_window;
mod notifications;
mod tray_badge;

use comail_core::config::Paths;
use comail_core::Core;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager};

pub(crate) use main_window::show_main;

/// True for a `mailto:` deep link (case-insensitive, tolerant of leading space).
fn is_mailto(s: &str) -> bool {
    s.trim_start().to_ascii_lowercase().starts_with("mailto:")
}

/// First `mailto:` argument in a process arg list, if any.
fn mailto_from_args<I: IntoIterator<Item = String>>(args: I) -> Option<String> {
    args.into_iter().find(|a| is_mailto(a))
}

#[derive(Default)]
struct MailtoQueue {
    pending: Vec<String>,
    last: Option<(String, std::time::Instant)>,
}

impl MailtoQueue {
    fn push(&mut self, url: &str, now: std::time::Instant) -> bool {
        let Ok(url) = tauri::Url::parse(url.trim()) else {
            return false;
        };
        // On cold start, argv and the deep-link plugin can report different
        // spellings of the same URL (for example an uppercase MAILTO scheme).
        if url.scheme() != "mailto"
            || self.last.as_ref().is_some_and(|(last, at)| {
                last == url.as_str()
                    && now.duration_since(*at) < std::time::Duration::from_millis(1500)
            })
        {
            return false;
        }
        self.pending.push(url.to_string());
        self.last = Some((url.into(), now));
        true
    }
}

type PendingMailtos = std::sync::Mutex<MailtoQueue>;

#[tauri::command]
fn take_pending_mailtos(state: tauri::State<'_, PendingMailtos>) -> Vec<String> {
    std::mem::take(&mut state.lock().unwrap().pending)
}

pub(crate) fn forward_mailto(app: &tauri::AppHandle, url: &str) {
    if app
        .state::<PendingMailtos>()
        .lock()
        .unwrap()
        .push(url, std::time::Instant::now())
    {
        show_main(app);
        let _ = app.emit_to("main", "deeplink:mailto", ());
    }
}

/// Resolve a persisted language setting ("system" | a code) to a concrete code.
/// Tauri menus have no built-in i18n, so the tray labels are localized here.
fn resolve_lang(setting: &str) -> String {
    if setting.is_empty() || setting == "system" {
        return std::env::var("LANG")
            .ok()
            .and_then(|l| l.split(['_', '.', '-']).next().map(str::to_string))
            .filter(|l| !l.is_empty())
            .unwrap_or_else(|| "en".into());
    }
    setting.to_string()
}

/// Localized tray menu labels: (open, quit). "Comail" is a proper noun and stays.
/// Add a match arm per language as catalogs are added on the frontend.
fn tray_labels(lang: &str) -> (String, String) {
    let (open, quit) = match lang {
        "es" => ("Abrir", "Salir"),
        "fr" => ("Ouvrir", "Quitter"),
        "zh" => ("打开", "退出"),
        "vi" => ("Mở", "Thoát"),
        _ => ("Open", "Quit"),
    };
    (format!("{open} Slim Email"), format!("{quit} Slim Email"))
}

pub struct AppState {
    pub core: Core,
}

/// Detect the GPU/session and choose a WebKitGTK renderer that actually works,
/// so a single Linux binary runs correctly on any hardware without the user
/// picking a launch script.
///
/// WebKitGTK's DMABUF renderer is broken on many Linux GPU and Wayland setups
/// and quietly drops the webview to software compositing (~100% CPU, laggy
/// scrolling). Turning it off is the safe default and is right for Intel, AMD,
/// nouveau, and anything on X11. The one case where the DMABUF path is both
/// working and faster is the proprietary NVIDIA driver under Wayland, once it
/// is pointed at NVIDIA's GBM backend. We detect that and configure it instead.
///
/// Every variable is only set when the user has not already set it, so an
/// explicit override from the environment always wins.
#[cfg(target_os = "linux")]
fn configure_linux_renderer() {
    use std::path::Path;

    // An explicit choice from the environment beats auto-detection.
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_some() {
        return;
    }

    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some()
        || std::env::var("XDG_SESSION_TYPE")
            .map(|s| s == "wayland")
            .unwrap_or(false);
    // The proprietary driver exposes this file; nouveau does not.
    let nvidia_proprietary = Path::new("/proc/driver/nvidia/version").exists();

    if wayland && nvidia_proprietary {
        // NVIDIA on Wayland: keep DMABUF on and route it through NVIDIA's GBM
        // backend, which is the fast path on RTX + Wayland machines.
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "0");
        if std::env::var_os("GBM_BACKEND").is_none() {
            std::env::set_var("GBM_BACKEND", "nvidia-drm");
        }
        if std::env::var_os("__GLX_VENDOR_LIBRARY_NAME").is_none() {
            std::env::set_var("__GLX_VENDOR_LIBRARY_NAME", "nvidia");
        }
        tracing::info!("linux renderer: NVIDIA + Wayland, DMABUF via nvidia-drm GBM backend");
    } else {
        // Intel, AMD, nouveau, or any X11 session: the DMABUF path is
        // unreliable, so disable it and use the plain GL renderer.
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
        tracing::info!("linux renderer: DMABUF disabled (safe default)");
    }
}

/// Log to stderr (dev) and to `<data_dir>/logs/comail.log` (packaged builds,
/// where stderr goes nowhere). The file is rotated once to `.1` when it
/// crosses 5 MB so it can't grow unbounded, and is readable by the user only.
/// `RUST_LOG` overrides the filter (e.g. `RUST_LOG=info,comail_core=debug`).
fn init_logging() {
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;
    use tracing_subscriber::Layer;

    // `info` by default: debug output names correspondents and subjects, so it
    // is opt-in. `html5ever`/`markup5ever` (pulled in via `ammonia` to sanitize
    // HTML email bodies) log a WARN for every message that contains malformed
    // HTML ("foster parenting not implemented" and friends). That's routine for
    // real email and nothing we can act on, so quiet those targets by default.
    let filter = || {
        tracing_subscriber::EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| "info,html5ever=off,markup5ever=off".into())
    };

    let file = (|| {
        let dir = Paths::default_dirs().data_dir.join("logs");
        std::fs::create_dir_all(&dir).ok()?;
        let path = dir.join("comail.log");
        let rotated = dir.join("comail.log.1");
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > 5 * 1024 * 1024) {
            let _ = std::fs::rename(&path, &rotated);
        }
        let mut options = std::fs::OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            options.mode(0o600);
            // `mode` only applies on create; tighten logs written before.
            for p in [&path, &rotated] {
                let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o600));
            }
        }
        options.open(path).ok()
    })();

    let registry =
        tracing_subscriber::registry().with(tracing_subscriber::fmt::layer().with_filter(filter()));
    match file {
        Some(f) => registry
            .with(
                tracing_subscriber::fmt::layer()
                    .with_ansi(false)
                    .with_writer(std::sync::Mutex::new(f))
                    .with_filter(filter()),
            )
            .init(),
        None => registry.init(),
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    init_logging();
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        os = std::env::consts::OS,
        "comail starting"
    );

    // An update from Comail keeps the old bundle name; rename it and restart
    // from the new one before anything opens.
    #[cfg(target_os = "macos")]
    if bundle_name::rename_and_relaunch() {
        std::process::exit(0);
    }

    // Pick a WebKitGTK rendering path that suits this machine's GPU. Must run
    // before the webview is created.
    #[cfg(target_os = "linux")]
    configure_linux_renderer();

    // Find the data folder (a custom one named by the pointer in the default
    // folder) and carry out a move scheduled in Settings, before anything opens
    // the database. A large move blocks here until it's copied and verified.
    let (data_paths, data_location) =
        comail_core::data_location::resolve_at_startup(&Paths::default_dirs().data_dir);
    tracing::info!(data_dir = %data_paths.data_dir.display(), "data folder");

    tauri::Builder::default()
        .manage(PendingMailtos::default())
        .manage(main_window::Visibility::default())
        .manage(compose_window::ComposeHandoff::default())
        .manage(tray_badge::TrayBadge::default())
        .manage(commands::DataLocationState::new(data_location))
        .plugin(tauri_plugin_opener::init())
        // Backstop for links the in-webview JS interception didn't catch
        // (email-body links in the sandboxed iframe, AI-answer links): open
        // web and mailto targets in the OS and cancel the in-app navigation.
        // Only the app itself and inline frames load in the window; data:,
        // blob:, file:, other tauri:// hosts and anything else from an email
        // would replace the app with a page the sender wrote.
        .plugin(
            // Pin the (unused) plugin-config type to `()`; only the runtime is
            // inferred. Without this the config type param can't be resolved.
            tauri::plugin::Builder::<_, ()>::new("comail-external-links")
                .on_navigation(|_webview, url| {
                    if is_app_navigation(url) {
                        return true;
                    }
                    if matches!(url.scheme(), "http" | "https" | "mailto") {
                        let _ = tauri_plugin_opener::open_url(url.as_str(), None::<&str>);
                    }
                    false
                })
                .build(),
        )
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        // "Start Slim Email when I sign in": a login item (Windows Run key,
        // macOS LaunchAgent, Linux XDG autostart entry) that passes
        // AUTOSTART_ARG so the launch can honor "Start minimized". Driven from
        // Rust commands. The entry keeps the app's old name, Comail: renamed,
        // the setting would read as off for everyone who had turned it on,
        // and the old entry would linger. The Windows installer hook
        // (windows/hooks.nsh) relies on this name too.
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .app_name("Comail")
                .arg(main_window::AUTOSTART_ARG)
                .build(),
        )
        // Remember the main window's geometry across restarts. VISIBLE is
        // deliberately left out of the flags: the window launches hidden
        // (tauri.conf `visible: false`) and the frontend reveals it, so a
        // restored "hidden" state would keep it invisible forever. The intro's
        // cinema backdrop is a transient full-screen window and must never be
        // saved or restored. Neither are pop-out compose windows: each has a
        // fresh label and opens over the main window, so a remembered spot
        // would only pile up stale entries or land them somewhere odd.
        .plugin(
            tauri_plugin_window_state::Builder::new()
                .with_state_flags(
                    tauri_plugin_window_state::StateFlags::SIZE
                        | tauri_plugin_window_state::StateFlags::POSITION
                        | tauri_plugin_window_state::StateFlags::MAXIMIZED
                        | tauri_plugin_window_state::StateFlags::FULLSCREEN,
                )
                .with_denylist(&["cinema-backdrop"])
                .with_filter(|label| !compose_window::is_compose_window(label))
                .build(),
        )
        // Single-instance must be registered before deep-link so a mailto click
        // while the app runs focuses the existing window instead of spawning a
        // second copy; the forwarded argv carries the link on Linux/Windows.
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            show_main(app);
            if let Some(url) = mailto_from_args(args) {
                forward_mailto(app, &url);
            }
        }))
        .plugin(tauri_plugin_deep_link::init())
        .setup(move |app| {
            #[cfg(target_os = "macos")]
            main_window::observe_fullscreen(app)?;
            // Keep "Start at sign-in" pointing at this copy of the app: the
            // login item stores the app's path, which changes when the app is
            // renamed or moved (the Windows update from Comail to Slim Email
            // installs to a new folder). Release builds only, so running a dev
            // build never takes over the login item.
            #[cfg(not(debug_assertions))]
            {
                use tauri_plugin_autostart::ManagerExt;
                let launcher = app.autolaunch();
                if launcher.is_enabled().unwrap_or(false) {
                    if let Err(e) = launcher.enable() {
                        tracing::warn!("autostart: could not refresh the login item: {e}");
                    }
                }
            }
            {
                use tauri_plugin_deep_link::DeepLinkExt;
                // Register as a mailto handler at runtime (needed for dev and for
                // Linux/Windows); bundled installers also declare it via the
                // deep-link `schemes` in tauri.conf.json.
                #[cfg(any(target_os = "linux", target_os = "windows"))]
                let _ = app.deep_link().register("mailto");
                // macOS delivers links via this callback; on Linux/Windows it
                // carries cold-start argv links too.
                let dl_handle = app.handle().clone();
                app.deep_link().on_open_url(move |event| {
                    for url in event.urls() {
                        forward_mailto(&dl_handle, url.as_str());
                    }
                });
                if let Ok(Some(urls)) = app.deep_link().get_current() {
                    for url in urls {
                        forward_mailto(app.handle(), url.as_str());
                    }
                }
            }
            // Cold start: a mailto passed straight on the command line.
            if let Some(url) = mailto_from_args(std::env::args()) {
                forward_mailto(app.handle(), &url);
            }
            let handle = app.handle().clone();
            // Expose the bundle resource dir to comail-core (which is Tauri-free)
            // so it can copy the bundled default embedding model on first run.
            if let Ok(res) = handle.path().resource_dir() {
                std::env::set_var("COMAIL_RESOURCE_DIR", res);
            }
            let (lang, start_minimized) = tauri::async_runtime::block_on(async move {
                let core = Core::start(data_paths)
                    .await
                    .expect("failed to start comail core");
                events::spawn_forwarder(handle.clone(), core.bus.subscribe());
                let settings = core.get_settings().await.unwrap_or_default();
                let lang = resolve_lang(&settings.language);
                handle.manage(AppState { core: core.clone() });
                apple_intents::install(&handle);
                notifications::spawn_dispatcher(handle.clone(), core);
                (lang, settings.start_minimized)
            });

            // Launched at sign-in with "Start minimized": stay in the tray
            // (the Dock on macOS) until the user opens the window.
            let args: Vec<String> = std::env::args().collect();
            if main_window::launch_hidden(&args, start_minimized) {
                tracing::info!("launched at sign-in; starting minimized");
                main_window::start_hidden(app.handle());
            }

            // Startup-show failsafes. The main window launches hidden
            // (tauri.conf `visible: false`, no white flash) and the frontend
            // reveals it; if that wiring ever fails, force it visible after a
            // grace period. And the intro's cinema backdrop must never
            // outlive the show, whatever happens in the webviews.
            {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_secs(10)).await;
                    main_window::recover_startup(&handle);
                    tokio::time::sleep(std::time::Duration::from_secs(80)).await;
                    if let Some(backdrop) = handle.get_webview_window("cinema-backdrop") {
                        tracing::warn!("cinema backdrop still open after 90s; forcing close");
                        let _ = backdrop.close();
                    }
                });
            }

            // Tray: closing the window hides it; sync keeps running.
            let (open_label, quit_label) = tray_labels(&lang);
            let open = MenuItem::with_id(app, "open", &open_label, true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", &quit_label, true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &quit])?;
            // macOS menu bar wants a monochrome template image (the system
            // tints it for light/dark/highlighted); elsewhere use the app icon.
            #[cfg(target_os = "macos")]
            let tray_icon =
                tauri::image::Image::from_bytes(include_bytes!("../icons/tray-template.png"))?;
            #[cfg(not(target_os = "macos"))]
            let tray_icon = app.default_window_icon().expect("window icon").clone();
            // The plain icon the unread badge is drawn onto.
            app.state::<tray_badge::TrayBadge>()
                .set_base(tray_icon.clone().to_owned());
            TrayIconBuilder::with_id(tray_badge::TRAY_ID)
                .icon(tray_icon)
                .icon_as_template(cfg!(target_os = "macos"))
                .tooltip("Slim Email")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "open" => show_main(app),
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    // Left click opens (works where the platform delivers
                    // click events; Linux appindicators are menu-only).
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_main(tray.app_handle());
                    }
                })
                .build(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    api.prevent_close();
                    main_window::hide_on_close(window);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::ui_ready,
            commands::cinema_close,
            compose_window::open_compose_window,
            compose_window::take_compose_payload,
            commands::list_accounts,
            commands::add_account_password,
            commands::test_connection,
            commands::set_account_display_name,
            commands::remove_account,
            commands::start_oauth,
            commands::reauth_account,
            commands::cancel_oauth,
            commands::list_threads,
            commands::get_thread,
            commands::get_body,
            commands::prepare_compose_source,
            commands::thread_unsubscribe_message,
            commands::unsubscribe_message,
            commands::sender_inbox_threads,
            commands::list_subscriptions,
            commands::get_attachment,
            commands::open_attachment,
            commands::save_attachment,
            commands::open_logs_dir,
            commands::fetch_notice,
            commands::data_location_status,
            commands::data_location_usage,
            commands::data_location_check,
            commands::data_location_schedule,
            commands::data_location_cancel,
            commands::data_location_forget,
            commands::open_data_dir,
            commands::focus_main_window,
            commands::main_window_stays_hidden,
            commands::autostart_enabled,
            commands::set_autostart,
            commands::set_tray_unread,
            take_pending_mailtos,
            commands::preview_attachment,
            commands::list_folders,
            commands::create_archive_folder,
            commands::perform_action,
            commands::undo_last,
            commands::cancel_send,
            commands::send_now,
            commands::save_draft,
            commands::get_draft,
            commands::reopen_draft,
            commands::delete_draft,
            commands::queue_send,
            commands::list_contacts,
            commands::suggest_contacts,
            commands::last_sending_account,
            commands::cancel_follow_up,
            commands::org_photos_status,
            commands::allow_org_photos,
            commands::search,
            commands::warm_search_embedding,
            commands::explain_search,
            commands::record_search_open,
            commands::clear_search_history,
            commands::list_snippets,
            commands::save_snippet,
            commands::delete_snippet,
            commands::use_snippet,
            commands::list_splits,
            commands::save_split,
            commands::set_split_color,
            commands::delete_split,
            commands::preview_rule_change,
            commands::find_matching_split,
            commands::explain_route,
            commands::move_to_tab,
            commands::preview_split_condition,
            commands::reorder_tabs,
            commands::list_labels,
            commands::save_label,
            commands::delete_label,
            commands::restore_auto_labels,
            commands::sync_now,
            commands::get_sync_status,
            commands::unread_counts,
            commands::tab_totals,
            commands::relabel_auto,
            commands::reroute_all,
            commands::get_settings,
            commands::sender_avatar,
            commands::set_settings,
            commands::export_settings,
            commands::inspect_settings_file,
            commands::import_settings,
            commands::print_page,
            commands::mcp_status,
            commands::mcp_get_token,
            commands::mcp_regenerate_token,
            commands::mcp_activity,
            commands::mcp_list_clients,
            commands::mcp_client_snippet,
            commands::mcp_install_client,
            commands::list_events,
            commands::events_for_message,
            commands::create_event,
            commands::rsvp_event,
            commands::update_event,
            commands::delete_event,
            commands::connect_calendar,
            commands::zoom_status,
            commands::connect_zoom,
            commands::disconnect_zoom,
            commands::disconnect_calendar,
            commands::list_calendars,
            commands::set_calendar_enabled,
            commands::set_calendar_color,
            commands::set_default_calendar,
            commands::calendar_sync_now,
            commands::connect_contacts,
            commands::disconnect_contacts,
            commands::list_contact_servers,
            commands::set_address_book_enabled,
            commands::contacts_sync_now,
            commands::get_contact_card,
            commands::list_calendar_logins,
            commands::ai_status,
            commands::latest_verification_code,
            commands::ai_list_models,
            commands::ai_usage_stats,
            commands::email_stats,
            commands::ai_plan_automation,
            commands::set_rule_webhook_token,
            commands::has_rule_webhook_token,
            commands::test_rule_webhook,
            commands::set_ai_key,
            commands::set_decision_key,
            commands::test_decision_provider,
            commands::create_category,
            commands::ai_command,
            commands::ai_search_filter,
            commands::ai_summarize,
            commands::ai_quick_replies,
            commands::ai_draft,
            commands::ai_draft_actions,
            commands::ai_translate,
            commands::detect_language,
            commands::ai_proofread,
            commands::ai_signature,
            commands::ai_learn_voice,
            commands::assistant_send,
            commands::assistant_stop,
            commands::assistant_decide,
            commands::assistant_list,
            commands::assistant_get,
            commands::assistant_rename,
            commands::assistant_delete,
            commands::embedding_status,
            commands::semantic_reindex,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|_app, _event| {
            // macOS reactivation (Dock-icon click, and clicking a notification
            // that activates the app) fires Reopen with the window hidden to the
            // tray - re-show it so the app actually appears.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = _event {
                show_main(_app);
            }
        });
}

/// Whether a navigation stays inside the app: its own pages (tauri://localhost
/// on macOS and Linux, http(s)://tauri.localhost on Windows, the dev server in
/// debug builds) and the blank or srcdoc documents of its inline frames.
fn is_app_navigation(url: &tauri::Url) -> bool {
    let host = url.host_str().unwrap_or("");
    match url.scheme() {
        "tauri" => host == "localhost",
        "http" | "https" if host == "tauri.localhost" => true,
        "http" if cfg!(debug_assertions) => host == "localhost" || host == "127.0.0.1",
        "about" => matches!(url.path(), "blank" | "srcdoc"),
        _ => false,
    }
}

#[cfg(test)]
mod mailto_tests {
    use super::*;
    #[test]
    fn links_wait_for_the_composer_and_duplicate_launch_events_open_once() {
        let mut links = MailtoQueue::default();
        let now = std::time::Instant::now();
        assert!(!links.push("https://example.org", now));
        assert!(links.push("mailto:a@example.org", now));
        assert!(!links.push(" MAILTO:a@example.org", now));
        assert!(links.push("mailto:b@example.org", now));
        assert_eq!(
            std::mem::take(&mut links.pending),
            ["mailto:a@example.org", "mailto:b@example.org"]
        );
        assert!(links.pending.is_empty());
        assert!(links.push(
            "mailto:b@example.org",
            now + std::time::Duration::from_secs(2)
        ));
    }
}
