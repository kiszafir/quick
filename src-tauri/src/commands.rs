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

    // Hotkey: register the new one; on failure restore the old one.
    if new.hotkey != old.hotkey {
        hotkey::parse(&new.hotkey)?;
        if let Err(e) = hotkey::register(&app, &new.hotkey) {
            let _ = hotkey::register(&app, &old.hotkey);
            return Err(e);
        }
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
    let status = backend::shared_status(&state.http, &backend_url()).await;
    *AppState::lock(&state.shared_status) = status;
    match status {
        SharedStatus::Enabled => "shared",
        SharedStatus::Disabled => "shared_disabled",
        SharedStatus::Unknown => "unknown",
    }
    .into()
}

#[tauri::command]
pub async fn test_connection(app: AppHandle) -> AppResult<String> {
    let state = app.state::<AppState>();
    let s = state.settings();
    if let Some(key) = secrets::get_api_key(s.provider) {
        ai::test_direct(&state.http, s.provider, &s.base_url, &key, &s.model).await?;
        return Ok(format!("Sikeres kapcsolat (saját kulcs, modell: {}).", s.model));
    }
    match backend::shared_status(&state.http, &backend_url()).await {
        SharedStatus::Enabled => Ok("A quick szerver elérhető, a közös kulcs aktív.".into()),
        SharedStatus::Disabled => Err(AppError::shared_disabled()),
        SharedStatus::Unknown => Err(AppError::backend_down()),
    }
}

// ---- Overlay ----------------------------------------------------------------

#[tauri::command]
pub fn hide_overlay(app: AppHandle, state: State<'_, AppState>) {
    state.cancel_job();
    overlay::hide(&app);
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
pub fn admin_logout(state: State<'_, AppState>) {
    *AppState::lock(&state.admin_token) = None;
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
    workflow::set_shared_status(&app, SharedStatus::Enabled);
    backend::admin_status(&state.http, &backend_url(), &token).await
}

#[tauri::command]
pub async fn admin_delete_key(app: AppHandle) -> AppResult<AdminStatus> {
    let state = app.state::<AppState>();
    let token = admin_token(&state)?;
    let r = backend::admin_delete_key(&state.http, &backend_url(), &token).await;
    forget_on_auth_error(&state, r)?;
    workflow::set_shared_status(&app, SharedStatus::Disabled);
    backend::admin_status(&state.http, &backend_url(), &token).await
}
