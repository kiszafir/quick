//! Global shortcuts (tauri-plugin-global-shortcut).
//!
//! - The **main hotkey** (default ⌘⇧Space) starts the capture workflow.
//! - **Esc** is registered globally *only while the overlay is visible*, so
//!   it closes the overlay without the overlay ever taking keyboard focus
//!   (taking focus would activate the whole app and bring the settings
//!   window forward when the overlay hides).
//! - While the settings window records a new hotkey, the main hotkey is
//!   suspended so the OS doesn't swallow the combination being recorded.

use std::str::FromStr;
use std::sync::Mutex;

use tauri::{AppHandle, Emitter};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

use crate::{ai::log, error::{AppError, AppResult}, workflow};

/// The currently registered main hotkey.
static MAIN: Mutex<Option<Shortcut>> = Mutex::new(None);

fn escape() -> Shortcut {
    Shortcut::new(None, Code::Escape)
}

fn main_shortcut() -> Option<Shortcut> {
    *MAIN.lock().unwrap_or_else(|p| p.into_inner())
}

/// Build the plugin with one handler that dispatches by shortcut.
pub fn plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri_plugin_global_shortcut::Builder::new()
        .with_handler(|app, shortcut, event| {
            if event.state() != ShortcutState::Pressed {
                return;
            }
            if shortcut.key == Code::Escape && shortcut.mods == Modifiers::empty() {
                // Let the overlay fade out; it then hides itself.
                let _ = app.emit_to(crate::overlay::LABEL, "overlay:dismiss", ());
            } else if Some(*shortcut) == main_shortcut() {
                workflow::trigger(app.clone());
            }
        })
        .build()
}

/// Parse and sanity-check a shortcut. Any single modifier (⌘/Ctrl/⌥/Alt)
/// plus one key is fine, e.g. `Cmd+Space`, `Ctrl+Q`. Function keys (F1–F24)
/// may also be used alone or with Shift. Plain or Shift-only letters are
/// refused because they would hijack normal typing.
pub fn parse(accelerator: &str) -> AppResult<Shortcut> {
    let shortcut = Shortcut::from_str(accelerator.trim())
        .map_err(|_| AppError::invalid(format!("Érvénytelen gyorsbillentyű: „{accelerator}”")))?;
    if shortcut.key == Code::Escape {
        return Err(AppError::invalid("Az Esc a válaszablak bezárására van fenntartva."));
    }
    let strong = Modifiers::SUPER | Modifiers::CONTROL | Modifiers::ALT;
    let is_function_key = format!("{:?}", shortcut.key).strip_prefix('F').is_some_and(|n| n.parse::<u8>().is_ok());
    if !shortcut.mods.intersects(strong) && !is_function_key {
        return Err(AppError::invalid(
            "Ehhez a billentyűhöz kell egy ⌘/Ctrl vagy ⌥/Alt módosító is (különben elvenné a normál gépelést). Az F1–F24 billentyűk önmagukban is használhatók.",
        ));
    }
    Ok(shortcut)
}

/// Full validation for a newly chosen hotkey: parse + system-conflict check.
pub fn validate(accelerator: &str) -> AppResult<Shortcut> {
    let shortcut = parse(accelerator)?;
    if let Some(reason) = crate::shortcut_check::conflict(&shortcut) {
        return Err(AppError::invalid(reason));
    }
    Ok(shortcut)
}

/// Replace the main hotkey with `accelerator`. On failure the previous one
/// stays registered.
pub fn register(app: &AppHandle, accelerator: &str) -> AppResult<()> {
    let shortcut = parse(accelerator)?;
    let gs = app.global_shortcut();
    let previous = main_shortcut();
    if let Some(prev) = previous {
        if prev == shortcut && gs.is_registered(prev) {
            return Ok(());
        }
        let _ = gs.unregister(prev);
    }
    match gs.register(shortcut) {
        Ok(()) => {
            *MAIN.lock().unwrap_or_else(|p| p.into_inner()) = Some(shortcut);
            log!("main hotkey registered: {accelerator}");
            Ok(())
        }
        Err(e) => {
            if let Some(prev) = previous {
                let _ = gs.register(prev);
            }
            Err(AppError::invalid(format!(
                "A(z) „{accelerator}” gyorsbillentyűt nem sikerült regisztrálni (lehet, hogy egy másik app vagy a rendszer használja): {e}"
            )))
        }
    }
}

/// Temporarily unregister the main hotkey (while recording a new one).
/// On macOS the app menu is removed too, otherwise its shortcuts (⌘Q quit,
/// ⌘W close, ⌘H hide, …) would act instead of being recorded.
pub fn suspend(app: &AppHandle) {
    if let Some(s) = main_shortcut() {
        let _ = app.global_shortcut().unregister(s);
    }
    #[cfg(target_os = "macos")]
    {
        let _ = app.remove_menu();
    }
}

/// Re-register the main hotkey and restore the app menu after `suspend`.
pub fn resume(app: &AppHandle) {
    if let Some(s) = main_shortcut() {
        let gs = app.global_shortcut();
        if !gs.is_registered(s) {
            let _ = gs.register(s);
        }
    }
    #[cfg(target_os = "macos")]
    if app.menu().is_none() {
        if let Ok(menu) = tauri::menu::Menu::default(app) {
            let _ = app.set_menu(menu);
        }
    }
}

/// Esc closes the overlay — only while it is visible.
pub fn enable_escape(app: &AppHandle) {
    let gs = app.global_shortcut();
    if !gs.is_registered(escape()) {
        let _ = gs.register(escape());
    }
}

pub fn disable_escape(app: &AppHandle) {
    let gs = app.global_shortcut();
    if gs.is_registered(escape()) {
        let _ = gs.unregister(escape());
    }
}
