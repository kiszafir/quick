//! Non-secret user settings, persisted as JSON in the OS app-config dir.
//!
//! The API key is deliberately NOT part of this struct — it lives in the OS
//! keychain (see `secrets.rs`).

use std::{fs, path::PathBuf};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::error::{AppError, AppResult};

/// URL of the `quick-proxy` Cloudflare Worker (shared-key mode).
///
/// This is a plain public URL, not a secret. Set it at build time with the
/// `QUICK_BACKEND_URL` env var (CI does this from a repo variable), or edit
/// the fallback below after deploying the Worker.
pub const BACKEND_URL: &str = match option_env!("QUICK_BACKEND_URL") {
    Some(url) => url,
    None => "https://quick-proxy.YOUR-SUBDOMAIN.workers.dev",
};

pub const DEFAULT_HOTKEY: &str = "CommandOrControl+Shift+Space";
pub const DEFAULT_SYSTEM_PROMPT: &str = "Answer concisely and clearly.";

/// Which API dialect quick speaks when the user has their own key.
///
/// TEMPORARY: the default is the OpenAI-compatible mode pointed at Gemini.
/// To make Anthropic the default again, change `#[default]` below to
/// `Anthropic` — the base URL / model defaults follow automatically.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Provider {
    /// Any OpenAI-compatible `/chat/completions` endpoint (Gemini, OpenAI, …).
    #[default]
    OpenaiCompatible,
    /// Anthropic's native Messages API (`/v1/messages`).
    Anthropic,
}

impl Provider {
    pub fn default_base_url(self) -> &'static str {
        match self {
            Provider::OpenaiCompatible => "https://generativelanguage.googleapis.com/v1beta/openai/",
            Provider::Anthropic => "https://api.anthropic.com",
        }
    }

    pub fn default_model(self) -> &'static str {
        match self {
            Provider::OpenaiCompatible => "gemini-2.5-flash",
            Provider::Anthropic => "claude-opus-5-5",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Corner {
    #[default]
    BottomRight,
    BottomLeft,
}

/// A remembered overlay position in physical pixels.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct SavedPosition {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub hotkey: String,
    pub corner: Corner,
    /// 0.3 – 1.0
    pub opacity: f64,
    pub auto_dismiss: bool,
    pub auto_dismiss_secs: u32,
    pub launch_at_login: bool,
    /// API dialect used with the user's own key.
    pub provider: Provider,
    pub model: String,
    /// Provider base URL (OpenAI-compatible: up to `/v1`, Anthropic: host).
    pub base_url: String,
    pub system_prompt: String,
    /// Where the user last dragged the overlay to (None → use `corner`).
    pub overlay_position: Option<SavedPosition>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hotkey: DEFAULT_HOTKEY.into(),
            corner: Corner::BottomRight,
            opacity: 0.9,
            auto_dismiss: false,
            auto_dismiss_secs: 20,
            launch_at_login: false,
            provider: Provider::default(),
            model: Provider::default().default_model().into(),
            base_url: Provider::default().default_base_url().trim_end_matches('/').into(),
            system_prompt: DEFAULT_SYSTEM_PROMPT.into(),
            overlay_position: None,
        }
    }
}

impl Settings {
    /// Clamp / normalise values coming from the UI or an edited JSON file.
    pub fn sanitized(mut self) -> Self {
        self.opacity = if self.opacity.is_finite() { self.opacity.clamp(0.3, 1.0) } else { 0.9 };
        self.auto_dismiss_secs = self.auto_dismiss_secs.clamp(3, 600);
        self.base_url = self.base_url.trim().trim_end_matches('/').to_string();
        if self.base_url.is_empty() {
            self.base_url = self.provider.default_base_url().trim_end_matches('/').into();
        }
        self.model = self.model.trim().to_string();
        if self.model.is_empty() {
            self.model = self.provider.default_model().into();
        }
        if self.system_prompt.trim().is_empty() {
            self.system_prompt = DEFAULT_SYSTEM_PROMPT.into();
        }
        if self.hotkey.trim().is_empty() {
            self.hotkey = DEFAULT_HOTKEY.into();
        }
        self
    }
}

fn settings_path(app: &AppHandle) -> AppResult<PathBuf> {
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|e| AppError::internal(format!("Nem található a konfigurációs mappa: {e}")))?;
    Ok(dir.join("settings.json"))
}

/// Load settings. Returns `(settings, first_run)`; a corrupt file falls back
/// to defaults instead of crashing.
pub fn load(app: &AppHandle) -> (Settings, bool) {
    let Ok(path) = settings_path(app) else {
        return (Settings::default(), true);
    };
    match fs::read_to_string(&path) {
        Ok(raw) => match serde_json::from_str::<Settings>(&raw) {
            Ok(s) => (s.sanitized(), false),
            Err(e) => {
                eprintln!("[quick] settings.json is invalid, using defaults: {e}");
                (Settings::default(), false)
            }
        },
        Err(_) => (Settings::default(), true),
    }
}

/// Persist settings atomically (write temp file, then rename).
pub fn save(app: &AppHandle, settings: &Settings) -> AppResult<()> {
    let path = settings_path(app)?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| AppError::internal(format!("Mentési hiba: {e}")))?;
    }
    let json = serde_json::to_string_pretty(settings)
        .map_err(|e| AppError::internal(format!("Mentési hiba: {e}")))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json).map_err(|e| AppError::internal(format!("Mentési hiba: {e}")))?;
    fs::rename(&tmp, &path).map_err(|e| AppError::internal(format!("Mentési hiba: {e}")))?;
    Ok(())
}
