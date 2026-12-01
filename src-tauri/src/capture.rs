//! Selection capture service.
//!
//! There is no portable "get the selected text" API, so we do what users do:
//!   1. remember the current clipboard contents,
//!   2. clear the clipboard,
//!   3. synthesise Cmd+C / Ctrl+C in the frontmost app,
//!   4. poll the clipboard until the copied text shows up,
//!   5. put the user's previous clipboard contents back.
//!
//! macOS needs the Accessibility permission for step 3 (the OS prompts once).

use std::{
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use enigo::{Direction, Enigo, Key, Keyboard, Settings as EnigoSettings};
use tauri::AppHandle;
use tauri_plugin_clipboard_manager::ClipboardExt;

use crate::error::{AppError, AppResult};

/// What was on the clipboard before we touched it.
enum Saved {
    Text(String),
    Image(tauri::image::Image<'static>),
    Nothing,
}

/// Capture the current selection as text. Blocking — call from a worker
/// thread (`spawn_blocking`), never from the main thread.
pub fn capture_selection(app: &AppHandle) -> AppResult<String> {
    // Without the Accessibility permission macOS silently drops synthetic
    // keystrokes, which would look like "nothing selected". Fail clearly
    // instead, before touching the clipboard.
    if !crate::permissions::accessibility_granted() {
        return Err(AppError::accessibility());
    }

    let clipboard = app.clipboard();

    // 1. Snapshot the clipboard (text first, then image; other formats are
    //    not supported by the clipboard plugin and cannot be restored).
    let saved = match clipboard.read_text() {
        Ok(t) if !t.is_empty() => Saved::Text(t),
        _ => match clipboard.read_image() {
            Ok(img) => Saved::Image(img.to_owned()),
            Err(_) => Saved::Nothing,
        },
    };

    // 2. Clear it so we can tell whether the copy actually produced anything.
    let _ = clipboard.clear();

    // 3. Wait for the user to let go of the hotkey modifiers, then copy.
    wait_for_modifier_release(Duration::from_millis(800));
    let copy_result = send_copy_keystroke(app);

    // 4. Poll for the copied text (apps can take a moment to respond).
    let mut captured: Option<String> = None;
    if copy_result.is_ok() {
        let deadline = Instant::now() + Duration::from_millis(600);
        while Instant::now() < deadline {
            thread::sleep(Duration::from_millis(25));
            if let Ok(t) = clipboard.read_text() {
                if !t.is_empty() {
                    captured = Some(t);
                    break;
                }
            }
        }
    }

    // 5. Restore the previous clipboard contents no matter what happened.
    let _ = match saved {
        Saved::Text(t) => clipboard.write_text(t),
        Saved::Image(img) => clipboard.write_image(&img),
        Saved::Nothing => clipboard.clear(),
    };

    copy_result?;
    match captured {
        Some(t) if !t.trim().is_empty() => Ok(t.trim().to_string()),
        _ => Err(AppError::empty_selection()),
    }
}

/// Synthesise the platform copy shortcut. Runs on the main thread because
/// macOS input APIs are not reliably thread-safe.
fn send_copy_keystroke(app: &AppHandle) -> AppResult<()> {
    let (tx, rx) = mpsc::channel::<AppResult<()>>();
    app.run_on_main_thread(move || {
        let _ = tx.send(press_copy());
    })
    .map_err(|_| AppError::accessibility())?;
    rx.recv_timeout(Duration::from_secs(2))
        .map_err(|_| AppError::accessibility())?
}

/// Raw virtual key code for "C". Using raw codes avoids keyboard-layout
/// lookups (which must run on the main thread on macOS and break on
/// non-QWERTY layouts).
#[cfg(target_os = "macos")]
const KEY_C: Key = Key::Other(8); // kVK_ANSI_C
#[cfg(target_os = "windows")]
const KEY_C: Key = Key::Other(0x43); // VK_C
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
const KEY_C: Key = Key::Unicode('c');

#[cfg(target_os = "macos")]
const COPY_MODIFIER: Key = Key::Meta;
#[cfg(not(target_os = "macos"))]
const COPY_MODIFIER: Key = Key::Control;

fn press_copy() -> AppResult<()> {
    let mut enigo = Enigo::new(&EnigoSettings::default()).map_err(|_| AppError::accessibility())?;
    let fail = |_| AppError::accessibility();

    // If the user is still holding Shift/Alt from the hotkey, release them
    // synthetically so the target app sees a clean Cmd+C, not Cmd+Shift+C.
    let _ = enigo.key(Key::Shift, Direction::Release);
    let _ = enigo.key(Key::Alt, Direction::Release);

    enigo.key(COPY_MODIFIER, Direction::Press).map_err(fail)?;
    let r = enigo.key(KEY_C, Direction::Click).map_err(fail);
    // Always release the modifier, even if the click failed.
    enigo.key(COPY_MODIFIER, Direction::Release).map_err(fail)?;
    r
}

/// Poll the physical keyboard state until Shift / Alt (and the Windows key)
/// are released, or the timeout elapses.
fn wait_for_modifier_release(timeout: Duration) {
    let deadline = Instant::now() + timeout;
    // Small initial delay: lets the hotkey's own key-up events arrive.
    thread::sleep(Duration::from_millis(60));
    while Instant::now() < deadline && platform::interfering_modifiers_down() {
        thread::sleep(Duration::from_millis(15));
    }
}

#[cfg(target_os = "macos")]
mod platform {
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventSourceFlagsState(state_id: i32) -> u64;
    }
    const HID_SYSTEM_STATE: i32 = 1;
    const SHIFT: u64 = 0x0002_0000;
    const ALT: u64 = 0x0008_0000;

    pub fn interfering_modifiers_down() -> bool {
        // SAFETY: pure query of global keyboard state, no pointers involved.
        let flags = unsafe { CGEventSourceFlagsState(HID_SYSTEM_STATE) };
        flags & (SHIFT | ALT) != 0
    }
}

#[cfg(target_os = "windows")]
mod platform {
    #[link(name = "user32")]
    extern "system" {
        fn GetAsyncKeyState(v_key: i32) -> i16;
    }
    const VK_SHIFT: i32 = 0x10;
    const VK_MENU: i32 = 0x12;
    const VK_LWIN: i32 = 0x5B;
    const VK_RWIN: i32 = 0x5C;

    pub fn interfering_modifiers_down() -> bool {
        [VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN]
            .iter()
            // SAFETY: GetAsyncKeyState is a simple, thread-safe query.
            .any(|&vk| unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000 != 0)
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod platform {
    pub fn interfering_modifiers_down() -> bool {
        false
    }
}
