//! Global hotkey service (tauri-plugin-global-shortcut).

use std::str::FromStr;

use tauri::AppHandle;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use crate::{error::{AppError, AppResult}, workflow};

/// Build the plugin with a handler that starts the capture workflow on
/// key-down of whatever shortcut is currently registered.
pub fn plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri_plugin_global_shortcut::Builder::new()
        .with_handler(|app, _shortcut, event| {
            if event.state() == ShortcutState::Pressed {
                workflow::trigger(app.clone());
            }
        })
        .build()
}

pub fn parse(accelerator: &str) -> AppResult<Shortcut> {
    Shortcut::from_str(accelerator.trim())
        .map_err(|_| AppError::invalid(format!("Érvénytelen gyorsbillentyű: „{accelerator}”")))
}

/// Replace whatever is registered with `accelerator`.
pub fn register(app: &AppHandle, accelerator: &str) -> AppResult<()> {
    let shortcut = parse(accelerator)?;
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    gs.register(shortcut).map_err(|e| {
        AppError::invalid(format!(
            "A(z) „{accelerator}” gyorsbillentyűt nem sikerült regisztrálni (lehet, hogy egy másik app használja): {e}"
        ))
    })
}
