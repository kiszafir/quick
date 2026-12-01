//! Overlay window management: placement (corner or remembered position),
//! show/hide, remembering drags, and the events the overlay page listens to.

use std::{sync::atomic::Ordering, time::Duration};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewWindow};

use crate::{
    error::AppError,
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
    /// Short preview of the captured selection (None while capturing).
    pub question: Option<String>,
    /// "own" | "shared" — which key path is answering.
    pub mode: &'static str,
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

pub fn emit_start(app: &AppHandle, question: Option<String>, mode: &'static str) {
    let _ = app.emit_to(LABEL, "overlay:start", StartPayload { question, mode });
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

/// Position and show the overlay, giving it keyboard focus (for `Esc`).
pub fn show(app: &AppHandle) {
    let Some(win) = window(app) else { return };
    place(app, &win);
    let _ = win.show();
    let _ = win.set_always_on_top(true);
    let _ = win.set_focus();
}

pub fn hide(app: &AppHandle) {
    if let Some(win) = window(app) {
        let _ = win.hide();
    }
}

/// Put the overlay at the remembered position if it is still on a
/// connected screen, otherwise in the configured corner of the screen that
/// contains the mouse cursor.
fn place(app: &AppHandle, win: &WebviewWindow) {
    let state = app.state::<AppState>();
    let s = state.settings();

    if let Some(SavedPosition { x, y }) = s.overlay_position {
        if point_on_any_monitor(app, x, y) {
            set_pos(&state, win, x, y);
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
    let scale = monitor.scale_factor();
    let size = win.outer_size().unwrap_or(tauri::PhysicalSize::new(400, 520));
    let margin = (MARGIN * scale) as i32;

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
                x >= p.x && y >= p.y && x < p.x + s.width as i32 - 40 && y < p.y + s.height as i32 - 40
            })
        })
        .unwrap_or(false)
}

/// Called on every `WindowEvent::Moved` of the overlay. User drags are
/// saved (debounced) so the overlay re-opens where the user left it.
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
        let snapshot = {
            let mut s = AppState::lock(&state.settings);
            s.overlay_position = Some(SavedPosition { x: pos.x, y: pos.y });
            s.clone()
        };
        *AppState::lock(&state.last_programmatic_pos) = Some((pos.x, pos.y));
        if let Err(e) = settings::save(&app, &snapshot) {
            eprintln!("[quick] could not save overlay position: {e}");
        }
    });
}
