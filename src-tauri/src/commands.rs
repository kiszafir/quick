//! Tauri commands invoked from the settings and overlay pages.
//! Thin layer: validates input and delegates to the services.

use serde::Serialize;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_clipboard_manager::ClipboardExt;

use crate::{
    ai,
    backend::{self, AdminStatus, SharedStatus},
    error::{AppError, AppResult},
    hotkey, overlay, secrets,
    settings::{self, Provider, Settings, BACKEND_URL},
    state::AppState,
    workflow,
};

fn backend_url() -> String {
    BACKEND_URL.trim_end_matches('/').to_string()
}

// ---- Settings ------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInfo {
    pub id: Provider,
    pub default_base_url: &'static str,
    pub default_model: &'static str,
    /// Whether a key for this provider is in the keychain (never the key).
    pub has_api_key: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    pub settings: Settings,
    pub providers: Vec<ProviderInfo>,
    pub backend_url: String,
    pub platform: &'static str,
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> SettingsView {
    let providers = [Provider::OpenaiCompatible, Provider::Anthropic]
        .into_iter()
        .map(|p| ProviderInfo {
            id: p,
            default_base_url: p.default_base_url(),
            default_model: p.default_model(),
            has_api_key: secrets::has_api_key(p),
        })
        .collect();
    SettingsView {
        settings: state.settings(),
        providers,
        backend_url: backend_url(),
        platform: std::env::consts::OS,
    }
}

#[tauri::command]
pub fn save_settings(app: AppHandle, state: State<'_, AppState>, settings: Settings) -> AppResult<Settings> {
    let old = state.settings();
    let mut new = settings.sanitized();

    // The overlay position is owned by drag events; changing the corner
    // resets it so the new corner takes effect.
    new.overlay_position = if new.corner != old.corner { None } else { old.overlay_position };

    // Hotkey: register the new one (`register` keeps the old one on failure).
    if new.hotkey != old.hotkey {
        hotkey::register(&app, &new.hotkey)?;
    }

    // Launch at login.
    if new.launch_at_login != old.launch_at_login {
        let autolaunch = app.autolaunch();
        let r = if new.launch_at_login { autolaunch.enable() } else { autolaunch.disable() };
        r.map_err(|e| AppError::internal(format!("Az automatikus indítás beállítása nem sikerült: {e}")))?;
    }

    settings::save(&app, &new)?;
    *AppState::lock(&state.settings) = new.clone();
    overlay::emit_config(&app);
    if new.provider != old.provider {
        // Own-key vs shared mode depends on which provider has a key.
        workflow::set_shared_status(&app, *AppState::lock(&state.shared_status));
    }
    Ok(new)
}

/// Validate, register and persist a newly recorded hotkey (only that
/// field, so other unsaved edits in the form are not saved by accident).
#[tauri::command]
pub fn set_hotkey(app: AppHandle, state: State<'_, AppState>, accelerator: String) -> AppResult<String> {
    let accelerator = accelerator.trim().to_string();
    ai::log!("hotkey requested: {accelerator}");
    if let Err(e) = hotkey::validate(&accelerator) {
        ai::log!("✗ hotkey rejected: {}", e.message);
        return Err(e);
    }
    if let Err(e) = hotkey::register(&app, &accelerator) {
        ai::log!("✗ hotkey registration failed: {}", e.message);
        return Err(e);
    }
    let snapshot = {
        let mut s = AppState::lock(&state.settings);
        s.hotkey = accelerator.clone();
        s.clone()
    };
    settings::save(&app, &snapshot)?;
    Ok(accelerator)
}

/// Pause / resume the main hotkey while the settings window records one.
#[tauri::command]
pub fn hotkey_recording(app: AppHandle, active: bool) {
    if active {
        hotkey::suspend(&app);
    } else {
        hotkey::resume(&app);
    }
}

#[tauri::command]
pub fn reset_overlay_position(app: AppHandle, state: State<'_, AppState>) -> AppResult<()> {
    let snapshot = {
        let mut s = AppState::lock(&state.settings);
        s.overlay_position = None;
        s.clone()
    };
    settings::save(&app, &snapshot)
}

// ---- API key (keychain) ---------------------------------------------------

#[tauri::command]
pub fn set_api_key(app: AppHandle, provider: Provider, key: String) -> AppResult<()> {
    secrets::set_api_key(provider, &key)?;
    workflow::set_shared_status(&app, *AppState::lock(&app.state::<AppState>().shared_status));
    Ok(())
}

#[tauri::command]
pub fn clear_api_key(app: AppHandle, provider: Provider) -> AppResult<()> {
    secrets::clear_api_key(provider)?;
    workflow::set_shared_status(&app, *AppState::lock(&app.state::<AppState>().shared_status));
    Ok(())
}

/// "own" | "shared" | "shared_disabled" | "unknown"
#[tauri::command]
pub async fn get_mode(app: AppHandle) -> String {
    let state = app.state::<AppState>();
    if secrets::has_api_key(state.settings().provider) {
        return "own".into();
    }
    let pinned = AppState::lock(&state.shared_status_pinned_until).is_some_and(|until| std::time::Instant::now() < until);
    let status = if pinned {
        *AppState::lock(&state.shared_status)
    } else {
        let fresh = backend::shared_status(&state.http, &backend_url()).await;
        *AppState::lock(&state.shared_status) = fresh;
        fresh
    };
    match status {
        SharedStatus::Enabled => "shared",
        SharedStatus::Disabled => "shared_disabled",
        SharedStatus::Unknown => "unknown",
    }
    .into()
}

/// Result of "Test connection", shown verbatim in Settings.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestReport {
    pub ok: bool,
    /// "own" | "shared"
    pub mode: &'static str,
    pub url: String,
    pub model: String,
    pub millis: u128,
    /// The model's reply on success, the real error message on failure.
    pub message: String,
}

/// Sends a tiny real streaming request through exactly the same code path
/// as the hotkey (same route resolution, same request, same SSE parser).
#[tauri::command]
pub async fn test_connection(app: AppHandle) -> TestReport {
    let state = app.state::<AppState>();
    let s = state.settings();
    ai::log!("Test connection pressed");
    let started = std::time::Instant::now();

    let resolved = match workflow::resolve_route(&s) {
        Ok(r) => r,
        Err(e) => {
            return TestReport {
                ok: false,
                mode: "own",
                url: String::new(),
                model: s.model.clone(),
                millis: 0,
                message: e.message,
            }
        }
    };
    let url = ai::request_url(&resolved.route);
    let model = resolved.model.clone().unwrap_or_else(|| "(szerver alapértelmezett)".into());
    let mode = if resolved.shared { "shared" } else { "own" };
    let ping = [ai::Message { role: "user", content: "Reply with exactly: ok".into() }];

    let result = ai::stream_chat(&state.http, &resolved.route, resolved.model.as_deref(), &ping, |_| {}).await;
    let millis = started.elapsed().as_millis();
    match result {
        Ok(reply) if !reply.trim().is_empty() => {
            if resolved.shared {
                workflow::set_shared_status(&app, SharedStatus::Enabled);
            }
            TestReport { ok: true, mode, url, model, millis, message: reply.trim().chars().take(200).collect() }
        }
        Ok(_) => TestReport {
            ok: false,
            mode,
            url,
            model,
            millis,
            message: "A kérés sikerült (HTTP 200), de nem jött szöveg a válaszban. Részletek a terminál naplójában.".into(),
        },
        Err(e) => {
            if e.kind == crate::error::ErrorKind::SharedDisabled {
                workflow::set_shared_status(&app, SharedStatus::Disabled);
            }
            TestReport { ok: false, mode, url, model, millis, message: e.message }
        }
    }
}

// ---- Overlay ----------------------------------------------------------------

#[tauri::command]
pub fn hide_overlay(app: AppHandle, state: State<'_, AppState>) {
    state.cancel_job();
    overlay::hide(&app);
}

/// The overlay page reports its content height; the window follows.
#[tauri::command]
pub fn resize_overlay(app: AppHandle, height: f64) {
    overlay::resize(&app, height);
}

#[tauri::command]
pub fn get_overlay_config(app: AppHandle) -> overlay::OverlayConfig {
    let s = app.state::<AppState>().settings();
    overlay::OverlayConfig { opacity: s.opacity, auto_dismiss: s.auto_dismiss, auto_dismiss_secs: s.auto_dismiss_secs }
}

#[tauri::command]
pub fn copy_to_clipboard(app: AppHandle, text: String) -> AppResult<()> {
    app.clipboard()
        .write_text(text)
        .map_err(|e| AppError::internal(format!("Másolás sikertelen: {e}")))
}

#[tauri::command]
pub fn open_settings(app: AppHandle) {
    crate::tray::show_settings(&app);
}

/// `true` when selection capture is allowed (always `true` off macOS).
#[tauri::command]
pub fn accessibility_status() -> bool {
    crate::permissions::accessibility_granted()
}

#[tauri::command]
pub fn open_accessibility_settings() -> AppResult<()> {
    crate::permissions::request_accessibility()
}

// ---- Admin --------------------------------------------------------------------

fn admin_token(state: &AppState) -> AppResult<String> {
    AppState::lock(&state.admin_token).clone().ok_or_else(AppError::admin_auth)
}

/// Clears the stored token when the server says it is no longer valid.
fn forget_on_auth_error<T>(state: &AppState, r: AppResult<T>) -> AppResult<T> {
    if matches!(&r, Err(e) if e.kind == crate::error::ErrorKind::AdminAuth) {
        *AppState::lock(&state.admin_token) = None;
    }
    r
}

#[tauri::command]
pub async fn admin_login(app: AppHandle, username: String, password: String) -> AppResult<AdminStatus> {
    let state = app.state::<AppState>();
    let token = backend::admin_login(&state.http, &backend_url(), username.trim(), &password).await?;
    *AppState::lock(&state.admin_token) = Some(token.clone());
    backend::admin_status(&state.http, &backend_url(), &token).await
}

#[tauri::command]
pub async fn admin_logout(app: AppHandle) {
    let state = app.state::<AppState>();
    let token = AppState::lock(&state.admin_token).take();
    if let Some(token) = token {
        backend::admin_logout(&state.http, &backend_url(), &token).await;
    }
}

#[tauri::command]
pub fn admin_is_logged_in(state: State<'_, AppState>) -> bool {
    AppState::lock(&state.admin_token).is_some()
}

#[tauri::command]
pub async fn admin_status(app: AppHandle) -> AppResult<AdminStatus> {
    let state = app.state::<AppState>();
    let token = admin_token(&state)?;
    let r = backend::admin_status(&state.http, &backend_url(), &token).await;
    forget_on_auth_error(&state, r)
}

#[tauri::command]
pub async fn admin_set_key(app: AppHandle, key: String) -> AppResult<AdminStatus> {
    let key = key.trim().to_string();
    if key.is_empty() {
        return Err(AppError::invalid("A közös kulcs nem lehet üres."));
    }
    let state = app.state::<AppState>();
    let token = admin_token(&state)?;
    let r = backend::admin_set_key(&state.http, &backend_url(), &token, &key).await;
    forget_on_auth_error(&state, r)?;
    ai::log!("admin: shared key saved on the server");
    pin_shared_status(&app, SharedStatus::Enabled);
    // The server confirmed the write; don't re-read (KV can lag ~1 min).
    Ok(AdminStatus { has_shared_key: true })
}

#[tauri::command]
pub async fn admin_delete_key(app: AppHandle) -> AppResult<AdminStatus> {
    let state = app.state::<AppState>();
    let token = admin_token(&state)?;
    let r = backend::admin_delete_key(&state.http, &backend_url(), &token).await;
    if let Err(e) = &r {
        ai::log!("✗ admin: deleting the shared key failed: {}", e.message);
    }
    forget_on_auth_error(&state, r)?;
    ai::log!("admin: shared key deleted on the server (kill switch)");
    pin_shared_status(&app, SharedStatus::Disabled);
    // The server confirmed the delete; don't re-read (KV can lag ~1 min).
    Ok(AdminStatus { has_shared_key: false })
}

/// Record an admin-made change and trust it for 90 s (see `AppState`).
fn pin_shared_status(app: &AppHandle, status: SharedStatus) {
    let state = app.state::<AppState>();
    *AppState::lock(&state.shared_status_pinned_until) =
        Some(std::time::Instant::now() + std::time::Duration::from_secs(90));
    workflow::set_shared_status(app, status);
}

/// Debug builds only: lets the automated UI self-test report to the terminal.
#[tauri::command]
pub fn debug_log(message: String) {
    if cfg!(debug_assertions) {
        ai::log!("selftest: {message}");
    }
}
