//! "Is this shortcut free?" — validation for the hotkey field.
//!
//! On macOS, registering a combination that a system shortcut already owns
//! (e.g. ⌘Space for Spotlight) still *succeeds*, yet it never fires, because
//! macOS handles it first. So conflicts are detected by reading the user's
//! actual system shortcut settings (`com.apple.symbolichotkeys`), plus a
//! short list of everyday app shortcuts that a global hotkey would break.

use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut};

/// Human-readable form: "⌘ ⇧ Space" on macOS, "Ctrl + Shift + Space" elsewhere.
pub fn pretty(s: &Shortcut) -> String {
    let mac = cfg!(target_os = "macos");
    let mut parts: Vec<String> = Vec::new();
    let m = s.mods;
    if mac {
        if m.contains(Modifiers::CONTROL) { parts.push("⌃".into()) }
        if m.contains(Modifiers::ALT) { parts.push("⌥".into()) }
        if m.contains(Modifiers::SHIFT) { parts.push("⇧".into()) }
        if m.contains(Modifiers::SUPER) { parts.push("⌘".into()) }
    } else {
        if m.contains(Modifiers::CONTROL) { parts.push("Ctrl".into()) }
        if m.contains(Modifiers::SUPER) { parts.push("Win".into()) }
        if m.contains(Modifiers::ALT) { parts.push("Alt".into()) }
        if m.contains(Modifiers::SHIFT) { parts.push("Shift".into()) }
    }
    let key = format!("{:?}", s.key);
    let key = key.strip_prefix("Key").or_else(|| key.strip_prefix("Digit")).unwrap_or(&key).to_string();
    parts.push(key);
    parts.join(if mac { " " } else { " + " })
}

/// `Some(reason)` if the shortcut is already taken by the system or would
/// break everyday shortcuts in every app.
pub fn conflict(s: &Shortcut) -> Option<String> {
    if let Some(name) = reserved_app_shortcut(s) {
        return Some(format!(
            "A(z) {} foglalt: ezt minden alkalmazás használja ({name}). Válassz másikat.",
            pretty(s)
        ));
    }
    #[cfg(target_os = "macos")]
    if let Some(name) = macos::system_shortcut(s) {
        return Some(format!(
            "A(z) {} már foglalt a macOS-ben: {name}. Válassz másikat, vagy kapcsold ki a rendszerben: Rendszerbeállítások → Billentyűzet → Billentyűparancsok.",
            pretty(s)
        ));
    }
    None
}

/// Shortcuts every app relies on (and ⌘C/Ctrl+C, which quick itself sends
/// to capture the selection).
fn reserved_app_shortcut(s: &Shortcut) -> Option<&'static str> {
    #[cfg(target_os = "macos")]
    let primary = Modifiers::SUPER;
    #[cfg(not(target_os = "macos"))]
    let primary = Modifiers::CONTROL;

    if s.mods == primary {
        let name = match s.key {
            Code::KeyC => "Másolás — a quick is ezzel olvassa ki a kijelölést",
            Code::KeyV => "Beillesztés",
            Code::KeyX => "Kivágás",
            Code::KeyA => "Az összes kijelölése",
            Code::KeyZ => "Visszavonás",
            #[cfg(target_os = "macos")]
            Code::KeyQ => "Kilépés",
            #[cfg(target_os = "macos")]
            Code::KeyW => "Ablak bezárása",
            #[cfg(target_os = "macos")]
            Code::KeyH => "Elrejtés",
            #[cfg(target_os = "macos")]
            Code::KeyM => "Kis méret",
            #[cfg(target_os = "macos")]
            Code::Tab => "Alkalmazásváltó",
            #[cfg(target_os = "macos")]
            Code::Backquote => "Váltás az app ablakai között",
            _ => return None,
        };
        return Some(name);
    }
    #[cfg(target_os = "macos")]
    if s.mods == Modifiers::SUPER | Modifiers::SHIFT && s.key == Code::Tab {
        return Some("Alkalmazásváltó");
    }
    #[cfg(not(target_os = "macos"))]
    if s.mods == Modifiers::ALT && matches!(s.key, Code::Tab | Code::F4) {
        return Some(if s.key == Code::Tab { "Alt+Tab ablakváltó" } else { "Ablak bezárása" });
    }
    None
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;
    use std::process::Command;

    const SHIFT: u64 = 0x2_0000;
    const CONTROL: u64 = 0x4_0000;
    const OPTION: u64 = 0x8_0000;
    const COMMAND: u64 = 0x10_0000;
    const MOD_MASK: u64 = SHIFT | CONTROL | OPTION | COMMAND;

    /// Well-known system shortcuts: (id, keycode, modifier mask, name). Used
    /// when the user's preferences file has no entry for that id (= the
    /// macOS default is active). An entry in the file always wins.
    const DEFAULTS: &[(u32, u16, u64, &str)] = &[
        (60, 49, CONTROL, "Előző beviteli forrás"),
        (61, 49, CONTROL | OPTION, "Következő beviteli forrás"),
        (64, 49, COMMAND, "Spotlight"),
        (65, 49, COMMAND | OPTION, "Spotlight Finder-keresés"),
        (28, 20, COMMAND | SHIFT, "Képernyőkép"),
        (29, 20, COMMAND | SHIFT | CONTROL, "Képernyőkép a vágólapra"),
        (30, 21, COMMAND | SHIFT, "Képernyőkép egy területről"),
        (31, 21, COMMAND | SHIFT | CONTROL, "Terület-képernyőkép a vágólapra"),
        (184, 23, COMMAND | SHIFT, "Képernyőkép-eszközök"),
        (32, 126, CONTROL, "Mission Control"),
        (33, 125, CONTROL, "Alkalmazásablakok"),
        (79, 123, CONTROL, "Egy térrel balra"),
        (81, 124, CONTROL, "Egy térrel jobbra"),
    ];

    fn name_for(id: u32) -> String {
        DEFAULTS
            .iter()
            .find(|d| d.0 == id)
            .map(|d| d.3.to_string())
            .unwrap_or_else(|| format!("rendszer-billentyűparancs (#{id})"))
    }

    /// The user's system shortcuts as (id, enabled, keycode, mods).
    fn user_shortcuts() -> Vec<(u32, bool, u16, u64)> {
        let Some(home) = std::env::var_os("HOME") else { return vec![] };
        let path = std::path::Path::new(&home).join("Library/Preferences/com.apple.symbolichotkeys.plist");
        let Ok(out) = Command::new("/usr/bin/plutil").args(["-convert", "json", "-o", "-"]).arg(&path).output() else {
            return vec![];
        };
        let Ok(json) = serde_json::from_slice::<serde_json::Value>(&out.stdout) else { return vec![] };
        let Some(map) = json.get("AppleSymbolicHotKeys").and_then(|v| v.as_object()) else { return vec![] };
        map.iter()
            .filter_map(|(id, entry)| {
                let id: u32 = id.parse().ok()?;
                let enabled = entry.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false);
                let params = entry.pointer("/value/parameters")?.as_array()?;
                let keycode = params.get(1)?.as_u64()? as u16;
                let mods = params.get(2)?.as_u64()? & MOD_MASK;
                Some((id, enabled, keycode, mods))
            })
            .collect()
    }

    pub fn system_shortcut(s: &Shortcut) -> Option<String> {
        let keycode = keycode(s.key)?;
        let mut mods = 0;
        if s.mods.contains(Modifiers::SHIFT) { mods |= SHIFT }
        if s.mods.contains(Modifiers::CONTROL) { mods |= CONTROL }
        if s.mods.contains(Modifiers::ALT) { mods |= OPTION }
        if s.mods.contains(Modifiers::SUPER) { mods |= COMMAND }

        let user = user_shortcuts();
        if let Some(hit) = user.iter().find(|u| u.1 && u.2 == keycode && u.3 == mods) {
            return Some(name_for(hit.0));
        }
        DEFAULTS
            .iter()
            .filter(|d| !user.iter().any(|u| u.0 == d.0)) // file entry overrides default
            .find(|d| d.1 == keycode && d.2 == mods)
            .map(|d| d.3.to_string())
    }

    /// macOS virtual key codes (kVK_*) for the keys a shortcut can use.
    fn keycode(code: Code) -> Option<u16> {
        use Code::*;
        Some(match code {
            KeyA => 0, KeyS => 1, KeyD => 2, KeyF => 3, KeyH => 4, KeyG => 5, KeyZ => 6, KeyX => 7,
            KeyC => 8, KeyV => 9, KeyB => 11, KeyQ => 12, KeyW => 13, KeyE => 14, KeyR => 15,
            KeyY => 16, KeyT => 17, Digit1 => 18, Digit2 => 19, Digit3 => 20, Digit4 => 21,
            Digit6 => 22, Digit5 => 23, Equal => 24, Digit9 => 25, Digit7 => 26, Minus => 27,
            Digit8 => 28, Digit0 => 29, BracketRight => 30, KeyO => 31, KeyU => 32,
            BracketLeft => 33, KeyI => 34, KeyP => 35, Enter => 36, KeyL => 37, KeyJ => 38,
            Quote => 39, KeyK => 40, Semicolon => 41, Backslash => 42, Comma => 43, Slash => 44,
            KeyN => 45, KeyM => 46, Period => 47, Tab => 48, Space => 49, Backquote => 50,
            Backspace => 51, Escape => 53, CapsLock => 57, F17 => 64, NumpadDecimal => 65,
            NumpadMultiply => 67, NumpadAdd => 69, NumLock => 71, NumpadDivide => 75,
            NumpadEnter => 76, NumpadSubtract => 78, F18 => 79, F19 => 80, NumpadEqual => 81,
            Numpad0 => 82, Numpad1 => 83, Numpad2 => 84, Numpad3 => 85, Numpad4 => 86,
            Numpad5 => 87, Numpad6 => 88, Numpad7 => 89, F20 => 90, Numpad8 => 91, Numpad9 => 92,
            F5 => 96, F6 => 97, F7 => 98, F3 => 99, F8 => 100, F9 => 101, F11 => 103, F13 => 105,
            F16 => 106, F14 => 107, F10 => 109, F12 => 111, F15 => 113, Insert => 114,
            Home => 115, PageUp => 116, Delete => 117, F4 => 118, End => 119, F2 => 120,
            PageDown => 121, F1 => 122, ArrowLeft => 123, ArrowRight => 124, ArrowDown => 125,
            ArrowUp => 126,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn copy_is_reserved() {
        let s = Shortcut::from_str("CommandOrControl+C").unwrap();
        assert!(conflict(&s).is_some());
    }

    #[test]
    fn ordinary_combos_are_free_of_app_conflicts() {
        for a in ["Control+Q", "Alt+K", "F8", "Shift+F5", "CommandOrControl+Shift+Space"] {
            let s = Shortcut::from_str(a).unwrap();
            assert!(reserved_app_shortcut(&s).is_none(), "{a}");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn spotlight_default_detected_when_not_overridden() {
        // ⌘Space is Spotlight unless the user's plist disables it.
        let s = Shortcut::from_str("CommandOrControl+Space").unwrap();
        let user = macos_user_disabled(64);
        assert_eq!(conflict(&s).is_some(), !user);
    }

    #[cfg(target_os = "macos")]
    fn macos_user_disabled(id: u32) -> bool {
        let home = std::env::var("HOME").unwrap();
        let out = std::process::Command::new("/usr/bin/plutil")
            .args(["-convert", "json", "-o", "-"])
            .arg(format!("{home}/Library/Preferences/com.apple.symbolichotkeys.plist"))
            .output()
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
        v.pointer(&format!("/AppleSymbolicHotKeys/{id}/enabled")).and_then(|e| e.as_bool()) == Some(false)
    }
}

/// Prints the verdict for sample combos on this machine:
/// `cargo test print_verdicts -- --ignored --nocapture`
#[cfg(test)]
#[test]
#[ignore]
fn print_verdicts() {
    for a in ["CommandOrControl+Space", "Control+Space", "Control+Q", "Alt+K", "F8", "Shift+F5", "Shift+A", "K",
              "CommandOrControl+Shift+Space", "CommandOrControl+Shift+3", "CommandOrControl+C", "CommandOrControl+Q", "Control+ArrowUp", "cmd+space", "ctrl+q", "f8", "Cmd+Shift+Space", "CommandOrControl+Numpad1"] {
        let verdict = match crate::hotkey::validate(a) {
            Ok(s) => format!("OK  → {}", pretty(&s)),
            Err(e) => format!("NO  → {}", e.message),
        };
        println!("{a:30} {verdict}");
    }
}
