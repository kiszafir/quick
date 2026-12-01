//! The user's own API keys, stored only in the OS keychain
//! (macOS Keychain / Windows Credential Manager) via the `keyring` crate.
//!
//! One keychain entry per provider, so switching between e.g. Gemini
//! (OpenAI-compatible) and Anthropic doesn't overwrite the other key.
//! Keys are never written to disk by us, never logged, and never sent back
//! to the webview — the UI only learns whether a key exists.

use keyring::Entry;

use crate::error::{AppError, AppResult};
use crate::settings::Provider;

const SERVICE: &str = "app.quick.desktop";

fn account(provider: Provider) -> &'static str {
    match provider {
        // Kept as the original account name so existing keys still work.
        Provider::OpenaiCompatible => "user-api-key",
        Provider::Anthropic => "user-api-key-anthropic",
    }
}

fn entry(provider: Provider) -> AppResult<Entry> {
    Entry::new(SERVICE, account(provider))
        .map_err(|e| AppError::internal(format!("A kulcstartó nem érhető el: {e}")))
}

/// Returns the stored key, or `None` if there is none (or the keychain is
/// unavailable — in that case we silently fall back to shared mode).
pub fn get_api_key(provider: Provider) -> Option<String> {
    let key = entry(provider).ok()?.get_password().ok()?;
    let key = key.trim().to_string();
    (!key.is_empty()).then_some(key)
}

pub fn has_api_key(provider: Provider) -> bool {
    get_api_key(provider).is_some()
}

pub fn set_api_key(provider: Provider, key: &str) -> AppResult<()> {
    let key = key.trim();
    if key.is_empty() {
        return Err(AppError::invalid("Az API-kulcs nem lehet üres."));
    }
    entry(provider)?
        .set_password(key)
        .map_err(|e| AppError::internal(format!("Nem sikerült menteni a kulcstartóba: {e}")))
}

pub fn clear_api_key(provider: Provider) -> AppResult<()> {
    match entry(provider)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(AppError::internal(format!("Nem sikerült törölni a kulcsot: {e}"))),
    }
}
