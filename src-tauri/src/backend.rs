//! Client for the `quick-proxy` Cloudflare Worker: public status check and
//! the admin API (login, set/delete shared key, status).
//!
//! The admin session token is held only in memory (see `AppState`), never
//! persisted. The admin password is sent once to `/admin/login` over HTTPS
//! and never stored.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{AppError, AppResult, ErrorKind};

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SharedStatus {
    Enabled,
    Disabled,
    /// Backend unreachable / not configured.
    Unknown,
}

/// Public, unauthenticated: is a shared key configured?
pub async fn shared_status(http: &reqwest::Client, backend_url: &str) -> SharedStatus {
    #[derive(Deserialize)]
    struct Status {
        shared: bool,
    }
    let Ok(resp) = http.get(format!("{backend_url}/status")).send().await else {
        return SharedStatus::Unknown;
    };
    if !resp.status().is_success() {
        return SharedStatus::Unknown;
    }
    match resp.json::<Status>().await {
        Ok(Status { shared: true }) => SharedStatus::Enabled,
        Ok(Status { shared: false }) => SharedStatus::Disabled,
        Err(_) => SharedStatus::Unknown,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminStatus {
    pub has_shared_key: bool,
}

pub async fn admin_login(http: &reqwest::Client, backend_url: &str, username: &str, password: &str) -> AppResult<String> {
    #[derive(Deserialize)]
    struct Login {
        token: String,
    }
    let resp = http
        .post(format!("{backend_url}/admin/login"))
        .json(&serde_json::json!({ "username": username, "password": password }))
        .send()
        .await?;
    match resp.status().as_u16() {
        200 => resp
            .json::<Login>()
            .await
            .map(|l| l.token)
            .map_err(|_| AppError::backend_down()),
        401 => Err(AppError::new(ErrorKind::AdminAuth, "Hibás felhasználónév vagy jelszó.")),
        429 => Err(AppError::rate_limited()),
        _ => Err(read_error(resp).await),
    }
}

pub async fn admin_status(http: &reqwest::Client, backend_url: &str, token: &str) -> AppResult<AdminStatus> {
    let resp = http
        .get(format!("{backend_url}/admin/status"))
        .bearer_auth(token)
        .send()
        .await?;
    check(resp).await?.json::<AdminStatus>().await.map_err(|_| AppError::backend_down())
}

pub async fn admin_set_key(http: &reqwest::Client, backend_url: &str, token: &str, key: &str) -> AppResult<()> {
    let resp = http
        .put(format!("{backend_url}/admin/key"))
        .bearer_auth(token)
        .json(&serde_json::json!({ "key": key }))
        .send()
        .await?;
    check(resp).await.map(|_| ())
}

pub async fn admin_delete_key(http: &reqwest::Client, backend_url: &str, token: &str) -> AppResult<()> {
    let resp = http
        .delete(format!("{backend_url}/admin/key"))
        .bearer_auth(token)
        .send()
        .await?;
    check(resp).await.map(|_| ())
}

/// Best effort: deletes the session from KV so the token stops working now.
pub async fn admin_logout(http: &reqwest::Client, backend_url: &str, token: &str) {
    let _ = http.post(format!("{backend_url}/admin/logout")).bearer_auth(token).send().await;
}

async fn check(resp: reqwest::Response) -> AppResult<reqwest::Response> {
    match resp.status().as_u16() {
        200..=299 => Ok(resp),
        401 => Err(AppError::admin_auth()),
        429 => Err(AppError::rate_limited()),
        _ => Err(read_error(resp).await),
    }
}

async fn read_error(resp: reqwest::Response) -> AppError {
    let status = resp.status().as_u16();
    let body: Option<Value> = resp.json().await.ok();
    let detail = body
        .as_ref()
        .and_then(|b| b.get("message").or_else(|| b.get("error")))
        .and_then(Value::as_str)
        .unwrap_or("");
    if status >= 500 || detail.is_empty() {
        AppError::backend_down()
    } else {
        AppError::new(ErrorKind::BackendDown, format!("Szerverhiba ({status}): {detail}"))
    }
}
