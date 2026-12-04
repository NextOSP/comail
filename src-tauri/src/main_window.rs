use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Manager, Window};

/// Passed by the OS login item that "Start comail when I sign in" registers,
/// so a launch at sign-in can be told apart from one the user started.
pub(crate) const AUTOSTART_ARG: &str = "--autostart";

/// Whether this launch should keep the main window hidden: started by the
/// login item with "Start minimized" on, and not to open a mailto link.
pub(crate) fn launch_hidden(args: &[String], start_minimized: bool) -> bool {
    start_minimized
        && args.iter().any(|a| a == AUTOSTART_ARG)
        && crate::mailto_from_args(args.iter().cloned()).is_none()
}

/// Keep the main window hidden at launch (the tray, or the Dock on macOS,
/// brings it back). Must run before the frontend asks whether to reveal it.
pub(crate) fn start_hidden(app: &AppHandle) {
    app.state::<Visibility>()
        .close_requested
        .store(true, Ordering::Relaxed);
}

/// Whether the main window should stay hidden: closed to the tray, or
/// launched minimized at sign-in and not opened since.
pub(crate) fn stays_hidden(app: &AppHandle) -> bool {
    app.state::<Visibility>()
        .close_requested
        .load(Ordering::Relaxed)
}

#[derive(Default)]
pub(crate) struct Visibility {
    /// The user wants the window hidden: they closed it to the tray, or it
    /// launched minimized at sign-in. Cleared when it is shown again.
    close_requested: AtomicBool,
    #[cfg(target_os = "macos")]
    last_exit_request: std::sync::Mutex<Option<std::time::Instant>>,
}

pub(crate) fn show_main(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(main) = handle.get_webview_window("main") else {
            return;
        };
        handle
            .state::<Visibility>()
            .close_requested
            .store(false, Ordering::Relaxed);
        let _ = main.show();
        let _ = main.unminimize();
        let _ = main.set_focus();
    });
}

pub(crate) fn recover_startup(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(main) = handle.get_webview_window("main") else {
            return;
        };
        if !handle
            .state::<Visibility>()
            .close_requested
            .load(Ordering::Relaxed)
            && !main.is_visible().unwrap_or(true)
        {
            tracing::warn!("main window still hidden after 10s; forcing show");
            let _ = main.show();
            let _ = main.set_focus();
        }
    });
}

pub(crate) fn hide_on_close(main: &Window) {
    let state = main.state::<Visibility>();
    state.close_requested.store(true, Ordering::Relaxed);
    #[cfg(target_os = "macos")]
    if main.is_fullscreen().unwrap_or(false) {
        if let Ok(native) = main.ns_window() {
            let window = unsafe { &*native.cast::<objc2_app_kit::NSWindow>() };
            if !window
                .styleMask()
                .contains(objc2_app_kit::NSWindowStyleMask::FullScreen)
            {
                return;
            }
            // AppKit can reject a transition without posting didExit. Let a later close retry.
            let now = std::time::Instant::now();
            let mut last = state.last_exit_request.lock().unwrap();
            if last.is_some_and(|at| now.duration_since(at) < std::time::Duration::from_secs(5)) {
                return;
            }
            *last = Some(now);
            drop(last);
            // Tauri's setter marks the window as windowed before AppKit finishes exiting.
            // A native toggle keeps the delegate's full-screen state until the transition ends.
            window.toggleFullScreen(None);
        }
        return;
    }
    let _ = main.hide();
}

#[cfg(target_os = "macos")]
pub(crate) fn observe_fullscreen(app: &tauri::App) -> tauri::Result<()> {
    use block2::RcBlock;
    use objc2_app_kit::{
        NSWindow, NSWindowDidEnterFullScreenNotification, NSWindowDidExitFullScreenNotification,
    };
    use objc2_foundation::NSNotificationCenter;

    let main = app
        .get_webview_window("main")
        .expect("configured main window");
    let native = main.ns_window()?;
    let center = NSNotificationCenter::defaultCenter();
    // AppKit retains both observers and delivers these notifications on the main thread.
    unsafe {
        let window = &*native.cast::<NSWindow>();
        let entering = main.clone();
        let did_enter = RcBlock::new(move |_| {
            if entering
                .state::<Visibility>()
                .close_requested
                .load(Ordering::Relaxed)
            {
                window.toggleFullScreen(None);
            }
        });
        let did_exit = RcBlock::new(move |_| {
            let state = main.state::<Visibility>();
            *state.last_exit_request.lock().unwrap() = None;
            if state.close_requested.load(Ordering::Relaxed) {
                let _ = main.hide();
            }
        });
        let _enter = center.addObserverForName_object_queue_usingBlock(
            Some(NSWindowDidEnterFullScreenNotification),
            Some(window),
            None,
            &did_enter,
        );
        let _exit = center.addObserverForName_object_queue_usingBlock(
            Some(NSWindowDidExitFullScreenNotification),
            Some(window),
            None,
            &did_exit,
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn only_a_sign_in_launch_with_the_option_on_starts_hidden() {
        assert!(launch_hidden(&args(&["comail", AUTOSTART_ARG]), true));
        // The option is off, or the user started comail themselves.
        assert!(!launch_hidden(&args(&["comail", AUTOSTART_ARG]), false));
        assert!(!launch_hidden(&args(&["comail"]), true));
        // A mailto link always opens the window.
        assert!(!launch_hidden(
            &args(&["comail", AUTOSTART_ARG, "mailto:a@example.org"]),
            true
        ));
    }
}
