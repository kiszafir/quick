//! quick — select text anywhere, press a global hotkey, get a streamed AI
//! answer in a small always-on-top overlay.
//!
//! Module map:
//! - `capture`   selection capture via the clipboard (copy → read → restore)
//! - `hotkey`    global shortcut registration
//! - `ai`        OpenAI-compatible streaming client (direct or via backend)
//! - `backend`   `quick-proxy` Worker client (status + admin API)
//! - `secrets`   user API key in the OS keychain
//! - `settings`  non-secret settings persisted as JSON
//! - `overlay`   overlay window placement / events
//! - `tray`      system-tray icon
//! - `workflow`  ties it all together for one hotkey press
//! - `commands`  Tauri commands for the webviews

mod ai;
mod backend;
mod capture;
mod commands;
mod error;
mod hotkey;
mod overlay;
mod panel;
mod permissions;
mod secrets;
mod settings;
mod shortcut_check;
mod state;
mod tray;
mod workflow;

use tauri::{Manager, WindowEvent};
use tauri_plugin_autostart::MacosLauncher;

use state::AppState;

pub fn run() {
    tauri::Builder::default()
        // Must be first: a second launch just opens the settings window.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            tray::show_settings(app);
        }))
        .plugin(tauri_plugin_store::Builder::default().build())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, Some(vec!["--autostart"])))
        .plugin(hotkey::plugin())
        .setup(|app| {
            let handle = app.handle().clone();

            // Menu-bar-only app on macOS: no Dock icon.
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            let (settings, first_run) = settings::load(&handle);
            let accelerator = settings.hotkey.clone();
            app.manage(AppState::new(settings));

            tray::create(&handle)?;

            // The overlay must never activate the app or surface Settings.
            if let Some(overlay_window) = app.get_webview_window(overlay::LABEL) {
                panel::make_non_activating(&overlay_window);
            }

            // A broken hotkey must not prevent startup — fall back to the
            // default and let the user fix it in settings.
            if let Err(e) = hotkey::register(&handle, &accelerator) {
                eprintln!("[quick] {e}");
                let _ = hotkey::register(&handle, settings::DEFAULT_HOTKEY);
            }

            // Start minimised to the tray; only show settings on first run so
            // new users know where the app lives.
            if first_run {
                tray::show_settings(&handle);
            }

            // Debug builds only: run a UI self-test script in the settings
            // webview (QUICK_SELFTEST_JS=/path/to/script.js).
            #[cfg(debug_assertions)]
            if let Ok(path) = std::env::var("QUICK_SELFTEST_JS") {
                let handle = handle.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(4));
                    if let (Ok(js), Some(win)) = (std::fs::read_to_string(&path), handle.get_webview_window("settings")) {
                        let _ = win.eval(&js);
                    }
                });
            }
            Ok(())
        })
        .on_window_event(|window, event| match (window.label(), event) {
            // Closing settings just hides it; the app keeps running in the tray.
            ("settings", WindowEvent::CloseRequested { api, .. }) => {
                api.prevent_close();
                let _ = window.hide();
            }
            ("overlay", WindowEvent::CloseRequested { api, .. }) => {
                api.prevent_close();
                let _ = window.hide();
            }
            ("overlay", WindowEvent::Moved(pos)) => {
                overlay::on_moved(window.app_handle(), *pos);
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_settings,
            commands::save_settings,
            commands::reset_overlay_position,
            commands::set_hotkey,
            commands::hotkey_recording,
            commands::resize_overlay,
            commands::set_api_key,
            commands::clear_api_key,
            commands::get_mode,
            commands::test_connection,
            commands::hide_overlay,
            commands::get_overlay_config,
            commands::copy_to_clipboard,
            commands::open_settings,
            commands::accessibility_status,
            commands::open_accessibility_settings,
            commands::admin_login,
            commands::admin_logout,
            commands::admin_is_logged_in,
            commands::admin_status,
            commands::admin_set_key,
            commands::admin_set_config,
            commands::admin_delete_key,
            commands::debug_log,
        ])
        .build(tauri::generate_context!())
        .expect("error while building quick")
        .run(|_app, event| {
            // Keep running in the tray when every window is hidden/closed.
            if let tauri::RunEvent::ExitRequested { api, code: None, .. } = event {
                api.prevent_exit();
            }
        });
}
