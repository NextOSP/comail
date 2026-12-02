use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Manager, Window};

#[derive(Default)]
pub(crate) struct Visibility {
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
