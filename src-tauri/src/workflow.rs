//! The core workflow: hotkey → capture selection → resolve key → stream
//! the answer into the overlay. Every failure becomes an overlay message.

use std::sync::atomic::Ordering;

use tauri::{AppHandle, Emitter, Manager};

use crate::{
    ai::{self, Route},
    backend::SharedStatus,
    capture,
    error::{AppError, ErrorKind},
    overlay, secrets,
    settings::{Provider, BACKEND_URL},
    state::AppState,
};

/// Resets `capture_busy` when dropped, even if the job is aborted.
struct BusyGuard<'a>(&'a AppState);
impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        self.0.capture_busy.store(false, Ordering::SeqCst);
    }
}

/// Entry point from the global hotkey. Cancels any running answer and
/// starts a new one.
pub fn trigger(app: AppHandle) {
    let state = app.state::<AppState>();
    if state.capture_busy.swap(true, Ordering::SeqCst) {
        return; // a capture is already in progress (key auto-repeat)
    }
    state.cancel_job();

    let job_app = app.clone();
    let handle = tauri::async_runtime::spawn(async move {
        let app = job_app;
        run(&app).await;
    });
    *AppState::lock(&state.current_job) = Some(handle);
}

async fn run(app: &AppHandle) {
    let state = app.state::<AppState>();

    // 1. Capture the selection BEFORE showing the overlay — showing it first
    //    would steal focus and we'd copy from our own window.
    let capture_app = app.clone();
    let captured = {
        let _busy = BusyGuard(&state);
        tauri::async_runtime::spawn_blocking(move || capture::capture_selection(&capture_app))
            .await
            .unwrap_or_else(|_| Err(AppError::internal("A kijelölés beolvasása megszakadt.")))
    };

    // 2. Resolve which key path to use.
    let settings = state.settings();
    //    Own key for the selected provider → direct; otherwise the shared
    //    backend. The backend is OpenAI-compatible, so a Claude model name
    //    is not forwarded there (the Worker then uses its DEFAULT_MODEL).
    let (route, mode, model) = match secrets::get_api_key(settings.provider) {
        Some(api_key) => (
            Route::Direct { provider: settings.provider, base_url: settings.base_url.clone(), api_key },
            "own",
            Some(settings.model.as_str()),
        ),
        None => (
            Route::Shared { backend_url: BACKEND_URL.trim_end_matches('/').to_string() },
            "shared",
            (settings.provider == Provider::OpenaiCompatible).then_some(settings.model.as_str()),
        ),
    };

    let selection = match captured {
        Ok(text) => text,
        Err(err) => {
            overlay::emit_config(app);
            overlay::emit_start(app, None, mode);
            overlay::show(app);
            overlay::emit_error(app, &err);
            return;
        }
    };

    // 3. Show the overlay with a spinner + preview of the question.
    overlay::emit_config(app);
    overlay::emit_start(app, Some(preview(&selection)), mode);
    overlay::show(app);

    // 4. Stream the answer.
    let messages = ai::build_messages(&settings.system_prompt, &selection);
    let result = ai::stream_chat(&state.http, &route, model, &messages, |delta| {
        overlay::emit_delta(app, delta);
    })
    .await;

    match result {
        Ok(answer) if answer.trim().is_empty() => overlay::emit_error(
            app,
            &AppError::new(ErrorKind::Provider, "A modell üres választ adott. Próbáld újra."),
        ),
        Ok(_) => {
            if mode == "shared" {
                set_shared_status(app, SharedStatus::Enabled);
            }
            overlay::emit_done(app);
        }
        Err(err) => {
            if err.kind == ErrorKind::SharedDisabled {
                set_shared_status(app, SharedStatus::Disabled);
            }
            overlay::emit_error(app, &err);
        }
    }
}

/// Cache the shared-key status and tell the settings window (mode badge).
pub fn set_shared_status(app: &AppHandle, status: SharedStatus) {
    let state = app.state::<AppState>();
    *AppState::lock(&state.shared_status) = status;
    let _ = app.emit_to("settings", "mode:changed", ());
}

/// First ~160 characters of the selection, on one line.
fn preview(text: &str) -> String {
    let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = one_line.chars().take(160).collect();
    if one_line.chars().count() > 160 {
        out.push('…');
    }
    out
}
