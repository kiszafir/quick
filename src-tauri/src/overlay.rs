//! Overlay window management: placement (corner or remembered position),
//! show/hide, remembering drags, and the events the overlay page listens to.

use std::{sync::atomic::Ordering, time::Duration};

use serde::Serialize;
use tauri::{AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, WebviewWindow};

use crate::{
    error::AppError,
    hotkey,
    settings::{self, Corner, SavedPosition},
    state::AppState,
};

pub const LABEL: &str = "overlay";
/// Gap between the overlay and the screen edge, in logical pixels.
const MARGIN: f64 = 12.0;

// ---- Events sent to the overlay page ------------------------------------

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartPayload {
    /// Set when the selection was too long and only its start was sent.
    pub truncated: Option<Truncation>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Truncation {
    pub original_chars: usize,
    pub sent_chars: usize,
}

#[derive(Clone, Serialize)]
pub struct DeltaPayload {
    pub text: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OverlayConfig {
    pub opacity: f64,
    pub auto_dismiss: bool,
    pub auto_dismiss_secs: u32,
}

pub fn emit_start(app: &AppHandle, truncated: Option<Truncation>) {
    let _ = app.emit_to(LABEL, "overlay:start", StartPayload { truncated });
}
pub fn emit_delta(app: &AppHandle, text: &str) {
    let _ = app.emit_to(LABEL, "overlay:delta", DeltaPayload { text: text.to_string() });
}
pub fn emit_done(app: &AppHandle) {
    let _ = app.emit_to(LABEL, "overlay:done", ());
}
pub fn emit_error(app: &AppHandle, err: &AppError) {
    let _ = app.emit_to(LABEL, "overlay:error", err);
}
pub fn emit_config(app: &AppHandle) {
    let s = app.state::<AppState>().settings();
    let _ = app.emit_to(
        LABEL,
        "overlay:config",
        OverlayConfig { opacity: s.opacity, auto_dismiss: s.auto_dismiss, auto_dismiss_secs: s.auto_dismiss_secs },
    );
}

// ---- Show / hide ----------------------------------------------------------

fn window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window(LABEL)
}

/// Position and show the overlay WITHOUT taking keyboard focus. Focusing
/// would activate the whole app, and hiding the overlay afterwards would
/// bring the settings window forward. Esc is handled by a global shortcut
/// that exists only while the overlay is visible.
pub fn show(app: &AppHandle) {
    let Some(win) = window(app) else { return };
    place(app, &win);
    let _ = win.show();
    let _ = win.set_always_on_top(true);
    hotkey::enable_escape(app);
}

pub fn hide(app: &AppHandle) {
    hotkey::disable_escape(app);
    if let Some(win) = window(app) {
        let _ = win.hide();
    }
}

/// Fixed overlay width and the height limits, in logical pixels. The page
/// reports its content height and the window is resized to fit.
pub const WIDTH: f64 = 340.0;
const MIN_HEIGHT: f64 = 44.0;
const MAX_HEIGHT: f64 = 420.0;

/// Resize to `content_height` (logical px), keeping the bottom edge where it
/// is, so the overlay grows upwards out of its corner.
pub fn resize(app: &AppHandle, content_height: f64) {
    let Some(win) = window(app) else { return };
    let state = app.state::<AppState>();
    let scale = win.scale_factor().unwrap_or(1.0);
    let height = content_height.clamp(MIN_HEIGHT, MAX_HEIGHT);
    let new_h = (height * scale).round() as i32;
    let (Ok(pos), Ok(size)) = (win.outer_position(), win.outer_size()) else { return };
    if (size.height as i32 - new_h).abs() <= 1 {
        return;
    }
    let bottom = pos.y + size.height as i32;
    let _ = win.set_size(LogicalSize::new(WIDTH, height));
    set_pos(&state, &win, pos.x, bottom - new_h);
}

/// Put the overlay at the remembered spot if it is still on a connected
/// screen, otherwise in the configured corner of the screen with the mouse.
/// Positions are anchored at the overlay's bottom-left corner.
fn place(app: &AppHandle, win: &WebviewWindow) {
    let state = app.state::<AppState>();
    let s = state.settings();
    let size = win.outer_size().unwrap_or(tauri::PhysicalSize::new(340, 120));

    if let Some(SavedPosition { x, y: bottom }) = s.overlay_position {
        if point_on_any_monitor(app, x, bottom - 20) {
            set_pos(&state, win, x, bottom - size.height as i32);
            return;
        }
    }

    let monitor = app
        .cursor_position()
        .ok()
        .and_then(|p| app.monitor_from_point(p.x, p.y).ok().flatten())
        .or_else(|| win.current_monitor().ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten());
    let Some(monitor) = monitor else { return };

    let area = monitor.work_area();
    let margin = (MARGIN * monitor.scale_factor()) as i32;
    let x = match s.corner {
        Corner::BottomRight => area.position.x + area.size.width as i32 - size.width as i32 - margin,
        Corner::BottomLeft => area.position.x + margin,
    };
    let y = area.position.y + area.size.height as i32 - size.height as i32 - margin;
    set_pos(&state, win, x, y);
}

fn set_pos(state: &AppState, win: &WebviewWindow, x: i32, y: i32) {
    *AppState::lock(&state.last_programmatic_pos) = Some((x, y));
    let _ = win.set_position(PhysicalPosition::new(x, y));
}

fn point_on_any_monitor(app: &AppHandle, x: i32, y: i32) -> bool {
    app.available_monitors()
        .map(|ms| {
            ms.iter().any(|m| {
                let (p, s) = (m.position(), m.size());
                x >= p.x && y >= p.y && x < p.x + s.width as i32 - 40 && y < p.y + s.height as i32
            })
        })
        .unwrap_or(false)
}

/// Called on every `WindowEvent::Moved` of the overlay. User drags are
/// saved (debounced) as the overlay's bottom-left corner.
pub fn on_moved(app: &AppHandle, pos: PhysicalPosition<i32>) {
    let state = app.state::<AppState>();
    if *AppState::lock(&state.last_programmatic_pos) == Some((pos.x, pos.y)) {
        return; // our own `set_position`, not a drag
    }
    let generation = state.move_generation.fetch_add(1, Ordering::SeqCst) + 1;
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(400)).await;
        let state = app.state::<AppState>();
        if state.move_generation.load(Ordering::SeqCst) != generation {
            return; // still dragging
        }
        let Some(win) = window(&app) else { return };
        let height = win.outer_size().map(|s| s.height as i32).unwrap_or(0);
        let snapshot = {
            let mut s = AppState::lock(&state.settings);
            s.overlay_position = Some(SavedPosition { x: pos.x, y: pos.y + height });
            s.clone()
        };
        *AppState::lock(&state.last_programmatic_pos) = Some((pos.x, pos.y));
        if let Err(e) = settings::save(&app, &snapshot) {
            eprintln!("[quick] could not save overlay position: {e}");
        }
    });
}
