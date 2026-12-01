//! The core workflow: hotkey → capture selection → resolve key → stream
//! the answer into the overlay. Every failure becomes an overlay message.

use std::sync::atomic::Ordering;

use tauri::{AppHandle, Emitter, Manager};

use crate::{
    ai::{self, log, Route},
    backend::SharedStatus,
    capture,
    error::{AppError, AppResult, ErrorKind},
    overlay, secrets,
    settings::{Provider, Settings, BACKEND_URL},
    state::AppState,
};

/// How one request will be sent.
pub struct ResolvedRoute {
    pub route: Route,
    /// Model to send (`None` → let the shared backend pick its default).
    pub model: Option<String>,
    pub shared: bool,
}

/// Decide own-key vs shared backend from the settings *at request time*,
/// and log the decision (never the key itself).
pub fn resolve_route(settings: &Settings) -> AppResult<ResolvedRoute> {
    let provider_name = match settings.provider {
        Provider::OpenaiCompatible => "OpenAI-compatible",
        Provider::Anthropic => "Anthropic",
    };
    log!(
        "settings in use → provider: {provider_name} | base URL: {} | model: {}",
        settings.effective_base_url(),
        settings.model
    );
    match secrets::lookup_api_key(settings.provider) {
        Ok(Some(api_key)) => {
            log!("own {provider_name} key: found in keychain ({} chars) → calling the provider directly", api_key.chars().count());
            Ok(ResolvedRoute {
                route: Route::Direct { provider: settings.provider, base_url: settings.effective_base_url(), api_key },
                model: Some(settings.model.clone()),
                shared: false,
            })
        }
        Ok(None) => {
            log!("own {provider_name} key: none saved → using the shared backend {BACKEND_URL}");
            if BACKEND_URL.contains("YOUR-SUBDOMAIN") {
                log!("✗ the shared backend URL is still the placeholder (set QUICK_BACKEND_URL or BACKEND_URL in settings.rs)");
                return Err(AppError::new(
                    ErrorKind::BackendDown,
                    "Nincs elmentett saját API-kulcs ehhez a szolgáltatóhoz, és a quick szerver címe még nincs beállítva. Adj meg saját kulcsot a beállításokban.",
                ));
            }
            Ok(ResolvedRoute {
                route: Route::Shared { backend_url: BACKEND_URL.trim_end_matches('/').to_string() },
                // The backend is OpenAI-compatible; don't forward Claude model names.
                model: (settings.provider == Provider::OpenaiCompatible).then(|| settings.model.clone()),
                shared: true,
            })
        }
        Err(e) => {
            log!("✗ keychain error while reading the {provider_name} key: {}", e.message);
            Err(e)
        }
    }
}

/// Longest selection sent to the model. Beyond this the start is sent, the
/// model is told it was cut, and the overlay shows a warning.
pub const MAX_SELECTION_CHARS: usize = 12_000;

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

    log!("hotkey pressed → capturing selection");
    let fail = |err: &AppError| {
        log!("✗ {}", err.message);
        overlay::emit_config(app);
        overlay::emit_start(app, None);
        overlay::show(app);
        overlay::emit_error(app, err);
    };
    let selection = match captured {
        Ok(text) => {
            log!("selection captured: {} chars", text.chars().count());
            text
        }
        Err(err) => return fail(&err),
    };
    let (selection, truncated) = truncate_selection(&selection);

    // 2. Resolve which key path to use, from the settings saved right now.
    let settings = state.settings();
    let resolved = match resolve_route(&settings) {
        Ok(r) => r,
        Err(err) => return fail(&err),
    };

    // 3. Show the overlay with a spinner.
    overlay::emit_config(app);
    overlay::emit_start(app, truncated);
    overlay::show(app);

    // 4. Stream the answer.
    let messages = ai::build_messages(&settings.system_prompt, &selection);
    let result = ai::stream_chat(&state.http, &resolved.route, resolved.model.as_deref(), &messages, |delta| {
        overlay::emit_delta(app, delta);
    })
    .await;

    match result {
        Ok(answer) if answer.trim().is_empty() => overlay::emit_error(
            app,
            &AppError::new(ErrorKind::Provider, "A modell üres választ adott. Próbáld újra."),
        ),
        Ok(_) => {
            if resolved.shared {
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

/// Cut very long selections to `MAX_SELECTION_CHARS` (on a char boundary)
/// and tell the model so it doesn't treat the text as complete.
fn truncate_selection(text: &str) -> (String, Option<overlay::Truncation>) {
    let total = text.chars().count();
    if total <= MAX_SELECTION_CHARS {
        return (text.to_string(), None);
    }
    let mut cut: String = text.chars().take(MAX_SELECTION_CHARS).collect();
    cut.push_str(&format!(
        "\n\n[Note: this selection was truncated to its first {MAX_SELECTION_CHARS} of {total} characters.]"
    ));
    (cut, Some(overlay::Truncation { original_chars: total, sent_chars: MAX_SELECTION_CHARS }))
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_selection_is_untouched() {
        let (text, info) = truncate_selection("hello");
        assert_eq!(text, "hello");
        assert!(info.is_none());
    }

    #[test]
    fn long_selection_is_cut_on_char_boundary() {
        let long = "é".repeat(MAX_SELECTION_CHARS + 500);
        let (text, info) = truncate_selection(&long);
        let info = info.expect("should be truncated");
        assert_eq!(info.original_chars, MAX_SELECTION_CHARS + 500);
        assert_eq!(info.sent_chars, MAX_SELECTION_CHARS);
        assert!(text.starts_with(&"é".repeat(MAX_SELECTION_CHARS)));
        assert!(text.contains("truncated"));
    }
}
