/**
 * quick-proxy — Cloudflare Worker that lets quick users without their own
 * API key use a shared key, with a remote kill switch.
 *
 * Two shared keys can be stored, one per provider:
 *   - "openai-compatible"  any OpenAI-compatible API (Gemini, OpenAI, …)
 *   - "anthropic"          Anthropic's native Messages API (Claude)
 * The admin picks the ACTIVE provider; /chat uses that provider's key. If
 * the active provider has no key, shared access is off.
 *
 * Whatever the provider, /chat always answers with an OpenAI-compatible SSE
 * stream (Anthropic's stream is translated here), so every app version can
 * read it. Keys live ONLY in KV and are never returned by any endpoint.
 *
 * Routes
 *   GET    /status         public  → { shared, provider }
 *   POST   /chat           public  { messages } → SSE stream
 *                                    403 { error: "shared_disabled" } if off
 *   POST   /admin/login    { username, password } → { token, expiresIn }
 *   POST   /admin/logout   Bearer  → deletes the session
 *   GET    /admin/status   Bearer  → AdminStatus (see `statusJson`)
 *   PUT    /admin/key      Bearer  { key, provider? } → store a shared key
 *   PUT    /admin/config   Bearer  { provider?, openaiBaseUrl?, openaiModel?,
 *                                    anthropicModel? } → active provider etc.
 *   DELETE /admin/key      Bearer  ?provider=…  → delete that key;
 *                                  no parameter → delete ALL (KILL SWITCH)
 *
 * KV layout (namespace QUICK_KV)
 *   master_api_key            shared OpenAI-compatible key (may be absent)
 *   master_api_key_anthropic  shared Anthropic key (may be absent)
 *   shared_config             JSON: active provider, base URL, models
 *   session:<sha256(token)>   admin session, expires after 30 min
 *   rl:<scope>:<ip>:<window>  rate-limit counters, expire after 2 min
 */

export interface Env {
  QUICK_KV: KVNamespace;
  /** Worker secret: `wrangler secret put ADMIN_PASSWORD`. */
  ADMIN_PASSWORD?: string;
  ADMIN_USERNAME?: string;
  /** Defaults, used until the admin saves other values in the app. */
  PROVIDER_BASE_URL?: string;
  DEFAULT_MODEL?: string;
  ANTHROPIC_MODEL?: string;
  /** Anthropic API host (override only for local tests). */
  ANTHROPIC_BASE_URL?: string;
  /** /chat requests per minute per IP. */
  CHAT_RATE_LIMIT?: string;
}

type Provider = "openai-compatible" | "anthropic";
const PROVIDERS: Provider[] = ["openai-compatible", "anthropic"];
const KEY_NAMES: Record<Provider, string> = {
  "openai-compatible": "master_api_key", // original name, kept for existing deployments
  anthropic: "master_api_key_anthropic",
};
const CONFIG_NAME = "shared_config";

interface SharedConfig {
  provider: Provider;
  openaiBaseUrl: string;
  openaiModel: string;
  anthropicModel: string;
}

const SESSION_TTL_SECONDS = 30 * 60; // admin sessions last 30 minutes
const LOGIN_RATE_LIMIT = 5; // attempts per minute per IP
const MAX_BODY_BYTES = 64 * 1024;
const MAX_MESSAGES = 20;

const ANTHROPIC_VERSION = "2026-10-21";
const ANTHROPIC_FALLBACK_BETA = "server-side-fallback-2026-07-01";
const ANTHROPIC_MAX_TOKENS = 64_000; // streaming, so a generous cap is safe

/** Origins the quick webviews run on (macOS/Linux, Windows, dev server). */
const ALLOWED_ORIGINS = new Set(["tauri://localhost", "http://tauri.localhost", "https://tauri.localhost", "http://localhost:1420"]);

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    const cors = corsHeaders(request);
    if (request.method === "OPTIONS") return new Response(null, { status: 204, headers: cors });

    const url = new URL(request.url);
    const route = `${request.method} ${url.pathname.replace(/\/+$/, "") || "/"}`;

    let response: Response;
    try {
      response = await handle(route, url, request, env);
    } catch (err) {
      // Never leak internals, keys or message contents in errors or logs.
      console.error("unhandled error", err instanceof Error ? err.name : "unknown");
      response = json({ error: "internal_error" }, 500);
    }
    for (const [k, v] of Object.entries(cors)) response.headers.set(k, v);
    return response;
  },
} satisfies ExportedHandler<Env>;

async function handle(route: string, url: URL, request: Request, env: Env): Promise<Response> {
  switch (route) {
    case "GET /":
    case "GET /status": {
      const state = await loadState(env);
      return json({ shared: state.keys[state.config.provider] !== null, provider: state.config.provider });
    }
    case "POST /chat":
      return handleChat(request, env);
    case "POST /admin/login":
      return handleLogin(request, env);
    case "POST /admin/logout":
      return withAdmin(request, env, async (sessionKey) => {
        await env.QUICK_KV.delete(sessionKey);
        return json({ ok: true });
      });
    case "GET /admin/status":
      return withAdmin(request, env, async () => {
        const state = await loadState(env);
        return json(statusJson(state.config, has(state.keys)));
      });
    case "PUT /admin/key":
      return withAdmin(request, env, async () => {
        const body = await readJson<{ key?: unknown; provider?: unknown }>(request);
        if (body === TOO_LARGE) return json({ error: "payload_too_large" }, 413);
        const key = typeof body?.key === "string" ? body.key.trim() : "";
        if (!key || key.length > 512) return json({ error: "invalid_key", message: "Missing or invalid key" }, 400);
        const provider = body?.provider === undefined ? "openai-compatible" : parseProvider(body.provider);
        if (!provider) return json({ error: "invalid_provider", message: "Unknown provider" }, 400);
        const state = await loadState(env);
        await env.QUICK_KV.put(KEY_NAMES[provider], key);
        // Answer from what was just written (KV reads can lag for ~1 min).
        return json({ ok: true, ...statusJson(state.config, { ...has(state.keys), [provider]: true }) });
      });
    case "PUT /admin/config":
      return withAdmin(request, env, async () => {
        const body = await readJson<Record<string, unknown>>(request);
        if (body === TOO_LARGE) return json({ error: "payload_too_large" }, 413);
        if (!body || typeof body !== "object") return json({ error: "invalid_request" }, 400);
        const state = await loadState(env);
        const config = { ...state.config };
        if (body.provider !== undefined) {
          const provider = parseProvider(body.provider);
          if (!provider) return json({ error: "invalid_provider", message: "Unknown provider" }, 400);
          config.provider = provider;
        }
        if (body.openaiBaseUrl !== undefined) {
          const baseUrl = cleanBaseUrl(body.openaiBaseUrl);
          if (!baseUrl) return json({ error: "invalid_base_url", message: "Base URL must start with https://" }, 400);
          config.openaiBaseUrl = baseUrl;
        }
        for (const field of ["openaiModel", "anthropicModel"] as const) {
          if (body[field] === undefined) continue;
          const model = typeof body[field] === "string" ? (body[field] as string).trim() : "";
          if (!model || model.length > 100) return json({ error: "invalid_model", message: "Missing or invalid model" }, 400);
          config[field] = model;
        }
        await env.QUICK_KV.put(CONFIG_NAME, JSON.stringify(config));
        return json({ ok: true, ...statusJson(config, has(state.keys)) });
      });
    case "DELETE /admin/key":
      return withAdmin(request, env, async () => {
        const param = url.searchParams.get("provider");
        const targets = param === null ? PROVIDERS : [parseProvider(param)];
        if (targets.some((t) => t === null)) return json({ error: "invalid_provider", message: "Unknown provider" }, 400);
        const state = await loadState(env);
        const flags = has(state.keys);
        for (const provider of targets as Provider[]) {
          await env.QUICK_KV.delete(KEY_NAMES[provider]);
          flags[provider] = false;
        }
        return json({ ok: true, ...statusJson(state.config, flags) });
      });
    default:
      return json({ error: "not_found" }, 404);
  }
}

// ---------------------------------------------------------------------------
// Shared configuration
// ---------------------------------------------------------------------------

interface SharedState {
  config: SharedConfig;
  keys: Record<Provider, string | null>;
}

async function loadState(env: Env): Promise<SharedState> {
  const [rawConfig, openaiKey, anthropicKey] = await Promise.all([
    env.QUICK_KV.get(CONFIG_NAME),
    env.QUICK_KV.get(KEY_NAMES["openai-compatible"]),
    env.QUICK_KV.get(KEY_NAMES.anthropic),
  ]);
  const config: SharedConfig = {
    provider: "openai-compatible",
    openaiBaseUrl: cleanBaseUrl(env.PROVIDER_BASE_URL) ?? "https://generativelanguage.googleapis.com/v1beta/openai",
    openaiModel: env.DEFAULT_MODEL || "gemini-3.8-flash",
    anthropicModel: env.ANTHROPIC_MODEL || "claude-opus-5-5",
  };
  if (rawConfig) {
    try {
      const saved = JSON.parse(rawConfig) as Partial<SharedConfig>;
      config.provider = parseProvider(saved.provider) ?? config.provider;
      config.openaiBaseUrl = cleanBaseUrl(saved.openaiBaseUrl) ?? config.openaiBaseUrl;
      if (typeof saved.openaiModel === "string" && saved.openaiModel) config.openaiModel = saved.openaiModel;
      if (typeof saved.anthropicModel === "string" && saved.anthropicModel) config.anthropicModel = saved.anthropicModel;
    } catch {
      /* corrupt config → defaults */
    }
  }
  return { config, keys: { "openai-compatible": openaiKey, anthropic: anthropicKey } };
}

function has(keys: Record<Provider, string | null>): Record<Provider, boolean> {
  return { "openai-compatible": keys["openai-compatible"] !== null, anthropic: keys.anthropic !== null };
}

/** What the admin UI shows. Never contains a key. */
function statusJson(config: SharedConfig, keys: Record<Provider, boolean>) {
  return {
    hasSharedKey: keys[config.provider], // shared access works right now
    provider: config.provider,
    keys,
    openaiBaseUrl: config.openaiBaseUrl,
    openaiModel: config.openaiModel,
    anthropicModel: config.anthropicModel,
  };
}

function parseProvider(value: unknown): Provider | null {
  return value === "openai-compatible" || value === "anthropic" ? value : null;
}

/** https:// only (http://localhost allowed for local tests); no trailing slash. */
function cleanBaseUrl(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const url = value.trim().replace(/\/+$/, "").replace(/\/chat\/completions$/, "");
  if (url.length > 300) return null;
  return /^https:\/\/[^\s]+$/.test(url) || /^http:\/\/(localhost|127\.0\.0\.1)(:\d+)?(\/[^\s]*)?$/.test(url) ? url : null;
}

// ---------------------------------------------------------------------------
// /chat
// ---------------------------------------------------------------------------

type ChatMessage = { role: "system" | "user" | "assistant"; content: string };

async function handleChat(request: Request, env: Env): Promise<Response> {
  const limit = Number(env.CHAT_RATE_LIMIT ?? "20") || 20;
  if (!(await rateLimit(env, "chat", clientIp(request), limit))) {
    return json({ error: "rate_limited" }, 429, { "Retry-After": "60" });
  }

  const { config, keys } = await loadState(env);
  const sharedKey = keys[config.provider];
  if (!sharedKey) return json({ error: "shared_disabled" }, 403);

  // `model` from the client is ignored: the admin chooses the shared model.
  const body = await readJson<{ messages?: unknown }>(request);
  if (body === TOO_LARGE) return json({ error: "payload_too_large" }, 413);
  const messages = sanitizeMessages(body?.messages);
  if (!messages) return json({ error: "invalid_request", message: "messages must be a non-empty array" }, 400);

  let upstream: Response;
  try {
    upstream =
      config.provider === "anthropic"
        ? await callAnthropic(env, sharedKey, config.anthropicModel, messages)
        : await fetch(`${config.openaiBaseUrl}/chat/completions`, {
            method: "POST",
            headers: { Authorization: `Bearer ${sharedKey}`, "Content-Type": "application/json", Accept: "text/event-stream" },
            body: JSON.stringify({ model: config.openaiModel, messages, stream: true }),
          });
  } catch {
    return json({ error: "upstream_unreachable" }, 502);
  }

  if (!upstream.ok || !upstream.body) {
    // Pass rate limits through; everything else (incl. a bad SHARED key)
    // is a server-side problem from the client's point of view. The raw
    // provider body is not forwarded since it may echo request details.
    const status = upstream.status === 429 ? 429 : 502;
    let message = `Provider error ${upstream.status}`;
    try {
      const raw = (await upstream.json()) as unknown;
      const err = (Array.isArray(raw) ? raw[0] : raw) as { error?: { message?: string } };
      if (err?.error?.message && upstream.status !== 401 && upstream.status !== 403) message = err.error.message.slice(0, 200);
    } catch {
      /* ignore */
    }
    return json({ error: status === 429 ? "rate_limited" : "upstream_error", message }, status);
  }

  const stream = config.provider === "anthropic" ? upstream.body.pipeThrough(anthropicToOpenAiSse()) : upstream.body;
  return new Response(stream, {
    status: 200,
    headers: {
      "Content-Type": "text/event-stream; charset=utf-8",
      "Cache-Control": "no-cache, no-transform",
      "X-Accel-Buffering": "no",
    },
  });
}

function sanitizeMessages(input: unknown): ChatMessage[] | null {
  if (!Array.isArray(input) || input.length === 0 || input.length > MAX_MESSAGES) return null;
  const out: ChatMessage[] = [];
  for (const m of input) {
    if (!m || typeof m !== "object") return null;
    const { role, content } = m as Record<string, unknown>;
    if (role !== "system" && role !== "user" && role !== "assistant") return null;
    if (typeof content !== "string") return null;
    out.push({ role, content });
  }
  return out;
}

// ---------------------------------------------------------------------------
// Anthropic (Claude) — native Messages API over raw HTTP
// ---------------------------------------------------------------------------

/** Current-generation Claude models accept `output_config.effort`. */
function supportsEffort(model: string): boolean {
  return ["claude-opus-5", "claude-fable-5", "claude-mythos-5", "claude-sonnet-5", "claude-haiku-5"].some((p) => model.startsWith(p));
}

/** Models that take the server-side `fallbacks: "default"` parameter. */
function supportsFallbacks(model: string): boolean {
  return model.startsWith("claude-opus-5") || model.startsWith("claude-fable-5") || model.startsWith("claude-sonnet-5-5");
}

function callAnthropic(env: Env, apiKey: string, model: string, messages: ChatMessage[]): Promise<Response> {
  // The system prompt is a top-level field; only user/assistant turns go in `messages`.
  const system = messages.filter((m) => m.role === "system").map((m) => m.content).join("\n\n");
  const body: Record<string, unknown> = {
    model,
    max_tokens: ANTHROPIC_MAX_TOKENS,
    messages: messages.filter((m) => m.role !== "system"),
    stream: true,
  };
  if (system) body.system = system;
  // Short Q&A about a selection: low effort keeps answers fast.
  if (supportsEffort(model)) body.output_config = { effort: "low" };
  const headers: Record<string, string> = {
    "x-api-key": apiKey,
    "anthropic-version": ANTHROPIC_VERSION,
    "Content-Type": "application/json",
    Accept: "text/event-stream",
  };
  if (supportsFallbacks(model)) {
    // If a safety classifier declines, the API retries on a fallback model.
    body.fallbacks = "default";
    headers["anthropic-beta"] = ANTHROPIC_FALLBACK_BETA;
  }
  const base = (env.ANTHROPIC_BASE_URL || "https://api.anthropic.com").replace(/\/+$/, "").replace(/\/v1$/, "");
  return fetch(`${base}/v1/messages`, { method: "POST", headers, body: JSON.stringify(body) });
}

/**
 * Translate Anthropic's SSE events into OpenAI-style chunks:
 *   content_block_delta/text_delta → data: {"choices":[{"delta":{"content":…}}]}
 *   message_stop                   → data: [DONE]
 *   error / refusal                → data: {"error":{"message":…}}
 */
function anthropicToOpenAiSse(): TransformStream<Uint8Array, Uint8Array> {
  const decoder = new TextDecoder();
  const encoder = new TextEncoder();
  let buffer = "";
  let done = false;
  const send = (controller: TransformStreamDefaultController<Uint8Array>, payload: string) =>
    controller.enqueue(encoder.encode(`data: ${payload}\n\n`));

  const handleLine = (line: string, controller: TransformStreamDefaultController<Uint8Array>) => {
    if (done || !line.startsWith("data:")) return;
    let event: any;
    try {
      event = JSON.parse(line.slice(5).trim());
    } catch {
      return;
    }
    if (event?.type === "content_block_delta" && event.delta?.type === "text_delta" && event.delta.text) {
      send(controller, JSON.stringify({ choices: [{ index: 0, delta: { content: event.delta.text } }] }));
    } else if (event?.type === "message_delta" && event.delta?.stop_reason === "refusal") {
      send(controller, JSON.stringify({ error: { message: "The model declined to answer this request." } }));
    } else if (event?.type === "error") {
      send(controller, JSON.stringify({ error: { message: String(event.error?.message ?? "Provider error").slice(0, 200) } }));
    } else if (event?.type === "message_stop") {
      done = true;
      send(controller, "[DONE]");
    }
  };

  return new TransformStream({
    transform(chunk, controller) {
      buffer += decoder.decode(chunk, { stream: true });
      let newline: number;
      while ((newline = buffer.indexOf("\n")) !== -1) {
        handleLine(buffer.slice(0, newline).trim(), controller);
        buffer = buffer.slice(newline + 1);
      }
    },
    flush(controller) {
      handleLine(buffer.trim(), controller);
      if (!done) send(controller, "[DONE]");
    },
  });
}

// ---------------------------------------------------------------------------
// Admin auth: random session tokens stored in KV with a 30-minute TTL.
// Only the SHA-256 of the token is used as the KV key, so a KV listing never
// reveals usable tokens.
// ---------------------------------------------------------------------------

async function handleLogin(request: Request, env: Env): Promise<Response> {
  if (!(await rateLimit(env, "login", clientIp(request), LOGIN_RATE_LIMIT))) {
    return json({ error: "rate_limited" }, 429, { "Retry-After": "60" });
  }
  if (!env.ADMIN_PASSWORD) {
    return json({ error: "misconfigured", message: "ADMIN_PASSWORD secret is not set" }, 503);
  }
  const body = await readJson<{ username?: unknown; password?: unknown }>(request);
  const username = typeof body === "object" && body && typeof body.username === "string" ? body.username : "";
  const password = typeof body === "object" && body && typeof body.password === "string" ? body.password : "";
  const expectedUser = env.ADMIN_USERNAME || "admin";

  // Compare digests so the comparison time doesn't reveal the password.
  const [a, b, c, d] = await Promise.all([sha256(username), sha256(expectedUser), sha256(password), sha256(env.ADMIN_PASSWORD)]);
  if (!(timingSafeEqual(a, b) & timingSafeEqual(c, d))) return json({ error: "invalid_credentials" }, 401);

  const tokenBytes = crypto.getRandomValues(new Uint8Array(32));
  const token = toHex(tokenBytes);
  await env.QUICK_KV.put(await sessionKey(token), JSON.stringify({ sub: expectedUser, createdAt: Date.now() }), {
    expirationTtl: SESSION_TTL_SECONDS,
  });
  return json({ token, expiresIn: SESSION_TTL_SECONDS });
}

/** Runs `handler` only for a valid, unexpired session token. */
async function withAdmin(request: Request, env: Env, handler: (sessionKey: string) => Promise<Response>): Promise<Response> {
  const token = (request.headers.get("Authorization") ?? "").replace(/^Bearer\s+/i, "").trim();
  if (!/^[0-9a-f]{64}$/.test(token)) return json({ error: "unauthorized" }, 401);
  const key = await sessionKey(token);
  if ((await env.QUICK_KV.get(key)) === null) return json({ error: "unauthorized" }, 401);
  return handler(key);
}

async function sessionKey(token: string): Promise<string> {
  return `session:${toHex(await sha256(token))}`;
}

// ---------------------------------------------------------------------------
// Per-IP rate limiting counted in KV: one counter per IP per 60-second
// window. KV is eventually consistent and has no atomic increment, so this
// is approximate — fine for stopping abuse of the shared key. Note each
// counted request is one KV write (free plan: 1,000 writes/day).
// ---------------------------------------------------------------------------

async function rateLimit(env: Env, scope: string, ip: string, limit: number): Promise<boolean> {
  const windowId = Math.floor(Date.now() / 60_000);
  const key = `rl:${scope}:${ip}:${windowId}`;
  const count = Number((await env.QUICK_KV.get(key)) ?? "0") || 0;
  if (count >= limit) return false;
  // KV's minimum TTL is 60s; 120s comfortably outlives the window.
  await env.QUICK_KV.put(key, String(count + 1), { expirationTtl: 120 });
  return true;
}

function clientIp(request: Request): string {
  return request.headers.get("CF-Connecting-IP") ?? "unknown";
}

// ---------------------------------------------------------------------------
// Utilities
// ---------------------------------------------------------------------------

/**
 * CORS only for the quick app's own webview origins. (The desktop app calls
 * the Worker from Rust, which sends no Origin, so this mainly keeps random
 * websites from using the shared key through visitors' browsers.)
 */
function corsHeaders(request: Request): Record<string, string> {
  const origin = request.headers.get("Origin");
  if (!origin || !ALLOWED_ORIGINS.has(origin)) return {};
  return {
    "Access-Control-Allow-Origin": origin,
    "Access-Control-Allow-Methods": "GET, POST, PUT, DELETE, OPTIONS",
    "Access-Control-Allow-Headers": "Content-Type, Authorization",
    Vary: "Origin",
  };
}

function json(data: unknown, status = 200, extra: Record<string, string> = {}): Response {
  return new Response(JSON.stringify(data), {
    status,
    headers: { "Content-Type": "application/json; charset=utf-8", ...extra },
  });
}

const TOO_LARGE = Symbol("too_large");

async function readJson<T>(request: Request): Promise<T | null | typeof TOO_LARGE> {
  const length = Number(request.headers.get("Content-Length") ?? "0");
  if (length > MAX_BODY_BYTES) return TOO_LARGE;
  try {
    const text = await request.text();
    if (text.length > MAX_BODY_BYTES) return TOO_LARGE;
    return JSON.parse(text) as T;
  } catch {
    return null;
  }
}

async function sha256(text: string): Promise<Uint8Array> {
  return new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text)));
}

function timingSafeEqual(a: Uint8Array, b: Uint8Array): 0 | 1 {
  if (a.length !== b.length) return 0;
  let diff = 0;
  for (let i = 0; i < a.length; i++) diff |= a[i] ^ b[i];
  return diff === 0 ? 1 : 0;
}

function toHex(bytes: Uint8Array): string {
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}
