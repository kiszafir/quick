//! A single, serialisable error type shared by every service.
//!
//! Every failure path ends up as an [`AppError`] with a machine-readable
//! `kind` (so the UI can react, e.g. offer a "Settings" link) and a friendly,
//! user-facing Hungarian `message`. Nothing in here ever contains secrets.

use serde::Serialize;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    /// No text was selected (or the copy keystroke produced nothing).
    EmptySelection,
    /// The OS refused to let us synthesise the copy keystroke.
    Accessibility,
    /// Could not reach the AI provider / backend at all.
    Network,
    /// HTTP 429 from the provider or our backend.
    RateLimited,
    /// The API key was rejected.
    Auth,
    /// The shared key has been switched off by the admin (kill switch).
    SharedDisabled,
    /// Our backend answered with 5xx or garbage.
    BackendDown,
    /// The provider answered with a non-auth error (bad model, bad URL, …).
    Provider,
    /// Admin session missing or expired.
    AdminAuth,
    /// Invalid input from the settings UI (bad hotkey, empty key, …).
    InvalidInput,
    /// Keychain / file-system / anything else.
    Internal,
}

#[derive(Debug, Clone, Serialize)]
pub struct AppError {
    pub kind: ErrorKind,
    pub message: String,
}

impl AppError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into() }
    }

    pub fn empty_selection() -> Self {
        Self::new(
            ErrorKind::EmptySelection,
            "Nincs kijelölt szöveg. Jelölj ki valamit, majd nyomd meg újra a gyorsbillentyűt.",
        )
    }

    pub fn accessibility() -> Self {
        #[cfg(target_os = "macos")]
        let msg = "A kijelölt szöveg másolásához a quick-nek Kisegítő lehetőségek engedély kell (Rendszerbeállítások → Adatvédelem és biztonság → Kisegítő lehetőségek). Kapcsold be a quick-et, majd próbáld újra.";
        #[cfg(not(target_os = "macos"))]
        let msg = "Nem sikerült a kijelölt szöveget lemásolni.";
        Self::new(ErrorKind::Accessibility, msg)
    }

    pub fn network(detail: impl std::fmt::Display) -> Self {
        Self::new(
            ErrorKind::Network,
            format!("Hálózati hiba — ellenőrizd az internetkapcsolatot. ({detail})"),
        )
    }

    pub fn rate_limited() -> Self {
        Self::new(
            ErrorKind::RateLimited,
            "Túl sok kérés rövid idő alatt. Várj egy kicsit, és próbáld újra.",
        )
    }

    pub fn auth() -> Self {
        Self::new(
            ErrorKind::Auth,
            "Az API-kulcsot elutasította a szolgáltató. Ellenőrizd a kulcsot a beállításokban.",
        )
    }

    pub fn shared_disabled() -> Self {
        Self::new(
            ErrorKind::SharedDisabled,
            "A közös hozzáférés ki van kapcsolva — adj meg saját API-kulcsot a beállításokban.",
        )
    }

    pub fn backend_down() -> Self {
        Self::new(
            ErrorKind::BackendDown,
            "A quick szerver jelenleg nem érhető el. Próbáld később, vagy adj meg saját API-kulcsot.",
        )
    }

    pub fn admin_auth() -> Self {
        Self::new(ErrorKind::AdminAuth, "Az admin munkamenet lejárt — jelentkezz be újra.")
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::InvalidInput, message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Internal, message)
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for AppError {}

/// Map transport-level reqwest failures to friendly errors that keep the
/// real cause (DNS failure, TLS error, connection refused, …). reqwest's
/// own Display only says "error sending request", so walk the source chain.
impl From<reqwest::Error> for AppError {
    fn from(e: reqwest::Error) -> Self {
        let kind = if e.is_timeout() {
            "időtúllépés"
        } else if e.is_connect() {
            "a kapcsolat nem jött létre"
        } else {
            "kérés sikertelen"
        };
        AppError::network(format!("{kind}: {}", error_chain(&e.without_url())))
    }
}

/// "outer: inner: innermost" for any error with sources.
pub fn error_chain(e: &dyn std::error::Error) -> String {
    let mut parts = vec![e.to_string()];
    let mut source = e.source();
    while let Some(s) = source {
        let text = s.to_string();
        if parts.last() != Some(&text) {
            parts.push(text);
        }
        source = s.source();
    }
    parts.join(": ")
}

pub type AppResult<T> = Result<T, AppError>;
