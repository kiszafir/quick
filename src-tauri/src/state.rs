//! Shared application state, managed by Tauri (`app.state::<AppState>()`).

use std::sync::{
    atomic::{AtomicBool, AtomicU64},
    Mutex, MutexGuard,
};
use std::time::Duration;

use tauri::async_runtime::JoinHandle;

use crate::backend::SharedStatus;
use crate::settings::Settings;

pub struct AppState {
    pub settings: Mutex<Settings>,
    pub http: reqwest::Client,
    /// The currently running "capture → ask → stream" job, if any.
    pub current_job: Mutex<Option<JoinHandle<()>>>,
    /// Guards against hotkey auto-repeat starting several captures at once.
    pub capture_busy: AtomicBool,
    /// In-memory admin session token (never persisted).
    pub admin_token: Mutex<Option<String>>,
    /// Last position *we* moved the overlay to, so we can tell programmatic
    /// moves apart from user drags.
    pub last_programmatic_pos: Mutex<Option<(i32, i32)>>,
    /// Debounce counter for saving the dragged overlay position.
    pub move_generation: AtomicU64,
    /// Last known shared-key status from the backend.
    pub shared_status: Mutex<SharedStatus>,
    /// After an admin set/delete, trust `shared_status` until this moment
    /// instead of re-reading it: Cloudflare KV may serve the old value for
    /// up to a minute, which would make the UI claim the change failed.
    pub shared_status_pinned_until: Mutex<Option<std::time::Instant>>,
    /// Last known admin view of the shared keys; admin changes are merged
    /// into it locally (same KV-lag reason as above).
    pub admin_status: Mutex<Option<crate::backend::AdminStatus>>,
}

impl AppState {
    pub fn new(settings: Settings) -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .user_agent(concat!("quick/", env!("CARGO_PKG_VERSION")))
            .build()
            .expect("failed to build HTTP client");
        Self {
            settings: Mutex::new(settings),
            http,
            current_job: Mutex::new(None),
            capture_busy: AtomicBool::new(false),
            admin_token: Mutex::new(None),
            last_programmatic_pos: Mutex::new(None),
            move_generation: AtomicU64::new(0),
            shared_status: Mutex::new(SharedStatus::Unknown),
            shared_status_pinned_until: Mutex::new(None),
            admin_status: Mutex::new(None),
        }
    }

    /// Lock helper that survives a poisoned mutex instead of panicking.
    pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
        m.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn settings(&self) -> Settings {
        Self::lock(&self.settings).clone()
    }

    /// Abort the running job (if any).
    pub fn cancel_job(&self) {
        if let Some(job) = Self::lock(&self.current_job).take() {
            job.abort();
        }
    }
}
