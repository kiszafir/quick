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

/// Keychain service name. Debug builds can override it with
/// `QUICK_KEYCHAIN_SERVICE` so automated tests never touch real keys.
fn service() -> String {
    if cfg!(debug_assertions) {
        if let Ok(s) = std::env::var("QUICK_KEYCHAIN_SERVICE") {
            return s;
        }
    }
    SERVICE.to_string()
}

fn entry(provider: Provider) -> AppResult<Entry> {
    Entry::new(&service(), account(provider))
        .map_err(|e| AppError::internal(format!("A kulcstartó nem érhető el: {e}")))
}

/// Look up the stored key. `Ok(None)` means "no key saved"; `Err` means
/// the keychain refused or failed (e.g. a denied access prompt after an
/// unsigned dev rebuild) — callers must surface that instead of silently
/// falling back to shared mode.
pub fn lookup_api_key(provider: Provider) -> AppResult<Option<String>> {
    match entry(provider)?.get_password() {
        Ok(key) => {
            let key = key.trim().to_string();
            Ok((!key.is_empty()).then_some(key))
        }
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(AppError::internal(format!("A kulcstartó nem adta ki az API-kulcsot: {e}"))),
    }
}

/// Convenience for places where a keychain error can be treated as "no key".
pub fn get_api_key(provider: Provider) -> Option<String> {
    lookup_api_key(provider).ok().flatten()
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
