//! AI client. Two dialects, one streaming pipeline:
//!
//! - **OpenAI-compatible** `POST {base}/chat/completions` with
//!   `Authorization: Bearer <key>` (Gemini, OpenAI, OpenRouter, …). Also used
//!   for the `quick-proxy` backend, which passes the same SSE stream through.
//! - **Anthropic native** `POST {base}/v1/messages` with `x-api-key`
//!   (raw HTTP — there is no official Anthropic SDK for Rust).
//!
//! Both are parsed line by line from Server-Sent Events into text deltas.

use std::time::Duration;

use futures_util::StreamExt;
use serde::Serialize;
use serde_json::{json, Value};

use crate::error::{AppError, AppResult, ErrorKind};
use crate::settings::Provider;

/// Diagnostics go to stderr (the `npm run tauri dev` terminal). Never pass
/// API keys or selection text here.
macro_rules! log {
    ($($arg:tt)*) => { eprintln!("[quick] {}", format!($($arg)*)) };
}
pub(crate) use log;

/// Anthropic API version header sent with every native request.
const ANTHROPIC_VERSION: &str = "2026-10-21";
/// Beta flag for server-side refusal fallbacks (see `anthropic_body`).
const ANTHROPIC_FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";
/// Streaming, so a generous output cap doesn't risk HTTP timeouts.
const ANTHROPIC_MAX_TOKENS: u32 = 64_000;

/// Where a request goes and how it is authenticated.
pub enum Route {
    /// User's own key → provider directly. The backend is never contacted.
    Direct { provider: Provider, base_url: String, api_key: String },
    /// No own key → our Worker (OpenAI-compatible), which injects the shared
    /// key server-side. `model: None` lets the Worker pick its default.
    Shared { backend_url: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dialect {
    OpenAi,
    Anthropic,
}

impl Route {
    fn dialect(&self) -> Dialect {
        match self {
            Route::Direct { provider: Provider::Anthropic, .. } => Dialect::Anthropic,
            _ => Dialect::OpenAi,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Message {
    pub role: &'static str,
    pub content: String,
}

pub fn build_messages(system_prompt: &str, selection: &str) -> Vec<Message> {
    vec![
        Message { role: "system", content: system_prompt.to_string() },
        Message { role: "user", content: selection.to_string() },
    ]
}

/// Max time to wait for the next chunk before declaring the stream dead.
const CHUNK_TIMEOUT: Duration = Duration::from_secs(60);

/// `{base}/chat/completions`, tolerant of a trailing `/` and of users
/// pasting the full endpoint URL instead of the base URL.
fn openai_chat_url(base_url: &str) -> String {
    let base = base_url.trim().trim_end_matches('/');
    let base = base.strip_suffix("/chat/completions").unwrap_or(base);
    format!("{base}/chat/completions")
}

/// The request URL for a route (for requests and logs).
pub fn request_url(route: &Route) -> String {
    match route {
        Route::Direct { provider: Provider::OpenaiCompatible, base_url, .. } => openai_chat_url(base_url),
        Route::Direct { provider: Provider::Anthropic, base_url, .. } => anthropic_messages_url(base_url),
        Route::Shared { backend_url } => format!("{}/chat", backend_url.trim_end_matches('/')),
    }
}

/// `https://api.anthropic.com` and `https://api.anthropic.com/v1` both work.
fn anthropic_messages_url(base_url: &str) -> String {
    let base = base_url.trim_end_matches('/');
    let base = base.strip_suffix("/v1").unwrap_or(base);
    format!("{base}/v1/messages")
}

/// Current-generation Claude models accept `output_config.effort`.
fn supports_effort(model: &str) -> bool {
    ["claude-opus-5", "claude-fable-5", "claude-mythos-5", "claude-sonnet-5", "claude-haiku-5"]
        .iter()
        .any(|p| model.starts_with(p))
}

/// Models that take the server-side `fallbacks: "default"` parameter.
fn supports_fallbacks(model: &str) -> bool {
    model.starts_with("claude-opus-5") || model.starts_with("claude-fable-5") || model.starts_with("claude-sonnet-5-5")
}

/// Build the native Messages API body. The system prompt goes in the
/// top-level `system` field; only user/assistant turns go in `messages`.
fn anthropic_body(model: &str, messages: &[Message], stream: bool, max_tokens: u32) -> Value {
    let system: Vec<&str> = messages.iter().filter(|m| m.role == "system").map(|m| m.content.as_str()).collect();
    let turns: Vec<&Message> = messages.iter().filter(|m| m.role != "system").collect();
    let mut body = json!({
        "model": model,
        "max_tokens": max_tokens,
        "messages": turns,
        "stream": stream,
    });
    if !system.is_empty() {
        body["system"] = json!(system.join("\n\n"));
    }
    if supports_effort(model) {
        // Short Q&A about a selection: low effort keeps answers fast.
        body["output_config"] = json!({ "effort": "low" });
    }
    if supports_fallbacks(model) {
        // If a safety classifier declines, the API retries on a fallback
        // model inside the same call instead of just stopping.
        body["fallbacks"] = json!("default");
    }
    body
}

fn anthropic_request(http: &reqwest::Client, base_url: &str, api_key: &str, model: &str, body: &Value) -> reqwest::RequestBuilder {
    let mut req = http
        .post(anthropic_messages_url(base_url))
        .header("x-api-key", api_key)
        .header("anthropic-version", ANTHROPIC_VERSION)
        .json(body);
    if supports_fallbacks(model) {
        req = req.header("anthropic-beta", ANTHROPIC_FALLBACK_BETA);
    }
    req
}

/// Stream a chat completion, calling `on_delta` for every text fragment.
/// Returns the full answer text.
pub async fn stream_chat(
    http: &reqwest::Client,
    route: &Route,
    model: Option<&str>,
    messages: &[Message],
    mut on_delta: impl FnMut(&str),
) -> AppResult<String> {
    let url = request_url(route);
    let started = std::time::Instant::now();
    log!(
        "→ POST {url} | {} | model: {} | messages: {} | stream: true",
        match route {
            Route::Direct { provider: Provider::OpenaiCompatible, .. } => "OpenAI-compatible, Authorization: Bearer <own key>",
            Route::Direct { provider: Provider::Anthropic, .. } => "Anthropic native, x-api-key: <own key>",
            Route::Shared { .. } => "shared backend (no key sent)",
        },
        model.unwrap_or("(backend default)"),
        messages.len(),
    );
    let request = match route {
        Route::Direct { provider: Provider::OpenaiCompatible, api_key, .. } => http
            .post(&url)
            .bearer_auth(api_key)
            .json(&json!({ "model": model.unwrap_or_default(), "messages": messages, "stream": true })),
        Route::Direct { provider: Provider::Anthropic, base_url, api_key } => {
            let model = model.unwrap_or_default();
            anthropic_request(http, base_url, api_key, model, &anthropic_body(model, messages, true, ANTHROPIC_MAX_TOKENS))
        }
        Route::Shared { backend_url } => {
            let mut body = json!({ "messages": messages });
            if let Some(m) = model {
                body["model"] = json!(m);
            }
            http.post(format!("{backend_url}/chat")).json(&body)
        }
    };

    let response = match request.header("Accept", "text/event-stream").send().await {
        Ok(r) => r,
        Err(e) => {
            let err = AppError::from(e);
            log!("✗ request failed before any response: {}", err.message);
            return Err(err);
        }
    };

    let status = response.status();
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("?")
        .to_string();
    log!("← HTTP {} | content-type: {content_type} | {} ms", status.as_u16(), started.elapsed().as_millis());
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        log!("✗ error body: {}", snippet(&body, 600));
        let err = map_http_error(route, status.as_u16(), &body);
        log!("✗ shown to user: {}", err.message);
        return Err(err);
    }

    let dialect = route.dialect();
    let mut stream = response.bytes_stream();
    let mut buffer: Vec<u8> = Vec::new();
    let mut answer = String::new();
    let mut deltas = 0usize;
    let mut first_line: Option<String> = None;

    let result: AppResult<()> = async {
    loop {
        let next = tokio::time::timeout(CHUNK_TIMEOUT, stream.next())
            .await
            .map_err(|_| AppError::network("a válasz túl sokáig nem érkezett (60 mp)"))?;
        let Some(chunk) = next else { break };
        buffer.extend_from_slice(&chunk?);

        // Process complete lines; keep any partial line in the buffer.
        while let Some(pos) = buffer.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = buffer.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&line);
            let line = line.trim();
            if first_line.is_none() && !line.is_empty() {
                first_line = Some(snippet(line, 300));
            }
            match parse_sse_line(dialect, line)? {
                SseEvent::Delta(text) => {
                    deltas += 1;
                    answer.push_str(&text);
                    on_delta(&text);
                }
                SseEvent::Done => return Ok(()),
                SseEvent::Skip => {}
            }
        }
    }
    Ok(())
    }
    .await;

    match &result {
        Ok(()) => log!(
            "✓ stream finished | {deltas} text chunks | {} chars | {} ms",
            answer.chars().count(),
            started.elapsed().as_millis()
        ),
        Err(e) => log!("✗ stream error after {deltas} chunks: {}", e.message),
    }
    if result.is_ok() && answer.is_empty() {
        // Usually a format mismatch — show what the server actually sent.
        log!("✗ no text received; first stream line was: {}", first_line.as_deref().unwrap_or("(nothing)"));
    }
    result.map(|()| answer)
}

/// First `max` chars of `s`, on one line (for logs).
fn snippet(s: &str, max: usize) -> String {
    let one_line = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one_line.chars().count() > max {
        format!("{}…", one_line.chars().take(max).collect::<String>())
    } else {
        one_line
    }
}

enum SseEvent {
    Delta(String),
    Done,
    Skip,
}

fn parse_sse_line(dialect: Dialect, line: &str) -> AppResult<SseEvent> {
    let Some(data) = line.strip_prefix("data:") else {
        return Ok(SseEvent::Skip); // comments, `event:` lines, blank lines
    };
    let data = data.trim();
    if data == "[DONE]" {
        return Ok(SseEvent::Done);
    }
    let Ok(json) = serde_json::from_str::<Value>(data) else {
        return Ok(SseEvent::Skip);
    };
    // Both dialects can report errors mid-stream as `{ "error": { "message" } }`.
    if let Some(err) = json.get("error").filter(|e| e.is_object()) {
        let msg = err.get("message").and_then(Value::as_str).unwrap_or("ismeretlen hiba");
        return Err(AppError::new(ErrorKind::Provider, format!("A szolgáltató hibát jelzett: {msg}")));
    }

    let text = match dialect {
        Dialect::OpenAi => json.pointer("/choices/0/delta/content").and_then(Value::as_str),
        Dialect::Anthropic => match json.get("type").and_then(Value::as_str) {
            Some("content_block_delta") if json.pointer("/delta/type").and_then(Value::as_str) == Some("text_delta") => {
                json.pointer("/delta/text").and_then(Value::as_str)
            }
            Some("message_delta") if json.pointer("/delta/stop_reason").and_then(Value::as_str) == Some("refusal") => {
                return Err(AppError::new(ErrorKind::Provider, "A modell nem válaszolt erre a kérésre."));
            }
            Some("message_stop") => return Ok(SseEvent::Done),
            _ => None, // message_start, ping, thinking deltas, …
        },
    };
    Ok(match text {
        Some(t) if !t.is_empty() => SseEvent::Delta(t.to_string()),
        _ => SseEvent::Skip,
    })
}

/// Turn a non-2xx HTTP response into a friendly error.
fn map_http_error(route: &Route, status: u16, body: &str) -> AppError {
    // Gemini wraps its error object in a one-element array: `[{"error":…}]`.
    let json: Option<Value> = serde_json::from_str::<Value>(body).ok().map(|v| match v {
        Value::Array(mut items) if !items.is_empty() => items.swap_remove(0),
        other => other,
    });
    let error_code = json
        .as_ref()
        .and_then(|j| j.get("error"))
        .and_then(|e| e.as_str().map(str::to_string).or_else(|| {
            e.get("code").and_then(Value::as_str).map(str::to_string)
        }));
    let provider_msg = json
        .as_ref()
        .and_then(|j| j.pointer("/error/message").or_else(|| j.get("message")))
        .and_then(Value::as_str)
        .map(|s| s.chars().take(200).collect::<String>());

    if error_code.as_deref() == Some("shared_disabled") {
        return AppError::shared_disabled();
    }
    // Gemini answers a bad key with 400 "Please pass a valid API key".
    let mentions_key = provider_msg.as_deref().is_some_and(|m| m.to_lowercase().contains("api key"));
    if matches!(route, Route::Direct { .. }) && status == 400 && mentions_key {
        return AppError::new(
            ErrorKind::Auth,
            format!("{} ({status}: {})", AppError::auth().message, provider_msg.as_deref().unwrap_or("")),
        );
    }
    // Append the provider's own words to our friendly message.
    let with_detail = |e: AppError| match &provider_msg {
        Some(m) => AppError::new(e.kind, format!("{} ({status}: {m})", e.message)),
        None => AppError::new(e.kind, format!("{} (HTTP {status})", e.message)),
    };
    match (route, status) {
        (_, 429) => with_detail(AppError::rate_limited()),
        (Route::Direct { .. }, 401 | 403) => with_detail(AppError::auth()),
        (Route::Direct { .. }, 404) => with_detail(AppError::new(
            ErrorKind::Provider,
            "A modell vagy az alap-URL nem található. Ellenőrizd a beállításokat.",
        )),
        (Route::Direct { provider: Provider::Anthropic, .. }, 529) => AppError::new(
            ErrorKind::Provider,
            "Az Anthropic API most túlterhelt. Próbáld újra egy kicsit később.",
        ),
        (Route::Shared { .. }, 404) => AppError::backend_down(),
        (Route::Shared { .. }, s) if s >= 500 && error_code.is_none() => AppError::backend_down(),
        _ => AppError::new(
            ErrorKind::Provider,
            match provider_msg {
                Some(m) => format!("A szolgáltató hibát adott ({status}): {m}"),
                None => format!("A szolgáltató hibát adott ({status})."),
            },
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_openai_delta_and_done() {
        let line = r#"data: {"choices":[{"delta":{"content":"Hi"}}]}"#;
        assert!(matches!(parse_sse_line(Dialect::OpenAi, line).unwrap(), SseEvent::Delta(t) if t == "Hi"));
        assert!(matches!(parse_sse_line(Dialect::OpenAi, "data: [DONE]").unwrap(), SseEvent::Done));
        assert!(matches!(parse_sse_line(Dialect::OpenAi, ": keep-alive").unwrap(), SseEvent::Skip));
    }

    #[test]
    fn parses_anthropic_events() {
        let delta = r#"data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Szia"}}"#;
        assert!(matches!(parse_sse_line(Dialect::Anthropic, delta).unwrap(), SseEvent::Delta(t) if t == "Szia"));
        let thinking = r#"data: {"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":""}}"#;
        assert!(matches!(parse_sse_line(Dialect::Anthropic, thinking).unwrap(), SseEvent::Skip));
        assert!(matches!(parse_sse_line(Dialect::Anthropic, r#"data: {"type":"message_stop"}"#).unwrap(), SseEvent::Done));
        let err = r#"data: {"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#;
        assert!(parse_sse_line(Dialect::Anthropic, err).is_err());
        let refusal = r#"data: {"type":"message_delta","delta":{"stop_reason":"refusal"}}"#;
        assert!(parse_sse_line(Dialect::Anthropic, refusal).is_err());
    }

    #[test]
    fn anthropic_body_moves_system_prompt() {
        let msgs = build_messages("Be brief.", "What is Rust?");
        let body = anthropic_body("claude-opus-5-5", &msgs, true, 64_000);
        assert_eq!(body["system"], "Be brief.");
        assert_eq!(body["messages"].as_array().unwrap().len(), 1);
        assert_eq!(body["messages"][0]["role"], "user");
        assert_eq!(body["fallbacks"], "default");
        assert_eq!(body["output_config"]["effort"], "low");
    }

    #[test]
    fn openai_url_normalisation() {
        let want = "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions";
        assert_eq!(openai_chat_url("https://generativelanguage.googleapis.com/v1beta/openai/"), want);
        assert_eq!(openai_chat_url("https://generativelanguage.googleapis.com/v1beta/openai"), want);
        assert_eq!(openai_chat_url(" https://generativelanguage.googleapis.com/v1beta/openai/chat/completions "), want);
    }

    #[test]
    fn anthropic_url_normalisation() {
        assert_eq!(anthropic_messages_url("https://api.anthropic.com"), "https://api.anthropic.com/v1/messages");
        assert_eq!(anthropic_messages_url("https://api.anthropic.com/v1/"), "https://api.anthropic.com/v1/messages");
    }

    #[test]
    fn maps_gemini_bad_key_to_auth() {
        let route = Route::Direct { provider: Provider::OpenaiCompatible, base_url: "x".into(), api_key: "k".into() };
        let body = r#"[{"error":{"code":400,"message":"Please pass a valid API key","status":"INVALID_ARGUMENT"}}]"#;
        assert_eq!(map_http_error(&route, 400, body).kind, ErrorKind::Auth);
        let anthropic = Route::Direct { provider: Provider::Anthropic, base_url: "x".into(), api_key: "k".into() };
        let body = r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#;
        assert_eq!(map_http_error(&anthropic, 401, body).kind, ErrorKind::Auth);
    }

    #[test]
    fn maps_shared_disabled() {
        let route = Route::Shared { backend_url: "x".into() };
        let e = map_http_error(&route, 403, r#"{"error":"shared_disabled"}"#);
        assert_eq!(e.kind, ErrorKind::SharedDisabled);
    }
}

/// Live check against Gemini's real endpoint (network; run manually with
/// `cargo test live_gemini -- --ignored --nocapture`). Uses QUICK_TEST_GEMINI_KEY
/// if set, otherwise a fake key, which must yield the provider's real message.
#[cfg(test)]
mod live {
    use super::*;

    #[tokio::test]
    #[ignore]
    async fn live_gemini() {
        let key = std::env::var("QUICK_TEST_GEMINI_KEY").unwrap_or_else(|_| "fake-key-for-test".into());
        let route = Route::Direct {
            provider: Provider::OpenaiCompatible,
            base_url: "https://generativelanguage.googleapis.com/v1beta/openai/".into(),
            api_key: key,
        };
        let http = reqwest::Client::new();
        let msgs = build_messages("Answer concisely and clearly.", "Say hi in one word.");
        let r = stream_chat(&http, &route, Some("gemini-3.8-flash"), &msgs, |_| {}).await;
        match r {
            Ok(answer) => println!("ANSWER: {answer}"),
            Err(e) => println!("ERROR kind={:?} message={}", e.kind, e.message),
        }
    }
}
