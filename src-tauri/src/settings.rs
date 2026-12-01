//! Non-secret user settings, persisted with `tauri-plugin-store`
//! (`settings.json` in the app data dir, one store key per field).
//!
//! The API key is deliberately NOT part of this struct — it lives in the OS
//! keychain (see `secrets.rs`).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tauri::AppHandle;
use tauri_plugin_store::StoreExt;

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
            Provider::OpenaiCompatible => "gemini-3.8-flash",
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

/// A remembered overlay position in physical pixels: `x` is the left edge,
/// `y` the BOTTOM edge (the overlay grows upwards as its content grows).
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
    /// Base URL for the OpenAI-compatible provider (e.g. Gemini's
    /// `…/v1beta/openai`). Anthropic always uses its fixed API host.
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
            base_url: Provider::OpenaiCompatible.default_base_url().trim_end_matches('/').into(),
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
            self.base_url = Provider::OpenaiCompatible.default_base_url().trim_end_matches('/').into();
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

impl Settings {
    /// The base URL actually used for the selected provider.
    pub fn effective_base_url(&self) -> String {
        match self.provider {
            Provider::OpenaiCompatible => self.base_url.clone(),
            Provider::Anthropic => Provider::Anthropic.default_base_url().to_string(),
        }
    }
}

const STORE_FILE: &str = "settings.json";

/// Load settings. Returns `(settings, first_run)`; an unreadable store or
/// invalid values fall back to defaults instead of crashing.
pub fn load(app: &AppHandle) -> (Settings, bool) {
    let store = match app.store(STORE_FILE) {
        Ok(store) => store,
        Err(e) => {
            eprintln!("[quick] settings store unreadable, using defaults: {e}");
            return (Settings::default(), false);
        }
    };
    if store.is_empty() {
        return (Settings::default(), true);
    }
    let map: Map<String, Value> = store.entries().into_iter().collect();
    match serde_json::from_value::<Settings>(Value::Object(map)) {
        Ok(s) => (s.sanitized(), false),
        Err(e) => {
            eprintln!("[quick] invalid settings, using defaults: {e}");
            (Settings::default(), false)
        }
    }
}

/// Persist settings: every field becomes a store key, then flush to disk.
pub fn save(app: &AppHandle, settings: &Settings) -> AppResult<()> {
    let fail = |e: &dyn std::fmt::Display| AppError::internal(format!("Mentési hiba: {e}"));
    let store = app.store(STORE_FILE).map_err(|e| fail(&e))?;
    let Value::Object(fields) = serde_json::to_value(settings).map_err(|e| fail(&e))? else {
        return Err(AppError::internal("Mentési hiba: váratlan formátum"));
    };
    for (key, value) in fields {
        store.set(key, value);
    }
    store.save().map_err(|e| fail(&e))
}
