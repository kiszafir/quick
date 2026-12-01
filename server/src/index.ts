/**
 * quick-proxy — Cloudflare Worker that lets quick users without their own
 * API key use a shared key, with a remote kill switch.
 *
 * The shared key lives ONLY in KV (`QUICK_KV` / `master_api_key`). It never
 * ships in the desktop app and is never returned by any endpoint.
 *
 * Routes
 *   GET    /status         public  → { shared: boolean }
 *   POST   /chat           public  → streams an OpenAI-compatible SSE answer
 *                                    403 { error: "shared_disabled" } if no key
 *   POST   /admin/login    { username, password } → { token, expiresIn }
 *   POST   /admin/logout   Bearer  → deletes the session
 *   GET    /admin/status   Bearer  → { hasSharedKey }
 *   PUT    /admin/key      Bearer  { key } → store shared key
 *   DELETE /admin/key      Bearer  → delete shared key (KILL SWITCH)
 *
 * KV layout (namespace QUICK_KV)
 *   master_api_key            the shared provider key (may be absent)
 *   session:<sha256(token)>   admin session, expires after 30 min
 *   rl:<scope>:<ip>:<window>  rate-limit counters, expire after 2 min
 */

export interface Env {
  QUICK_KV: KVNamespace;
  /** Worker secret: `wrangler secret put ADMIN_PASSWORD`. */
  ADMIN_PASSWORD?: string;
  ADMIN_USERNAME?: string;
  /** OpenAI-compatible base URL (currently Gemini's). */
  PROVIDER_BASE_URL?: string;
  DEFAULT_MODEL?: string;
  /** Optional comma-separated allow-list; other models fall back to DEFAULT_MODEL. */
  ALLOWED_MODELS?: string;
  /** /chat requests per minute per IP. */
  CHAT_RATE_LIMIT?: string;
}

const KEY_NAME = "master_api_key";
const SESSION_TTL_SECONDS = 30 * 60; // admin sessions last 30 minutes
const LOGIN_RATE_LIMIT = 5; // attempts per minute per IP
const MAX_BODY_BYTES = 64 * 1024;
const MAX_MESSAGES = 20;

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
      response = await handle(route, request, env);
    } catch (err) {
      // Never leak internals, keys or message contents in errors or logs.
      console.error("unhandled error", err instanceof Error ? err.name : "unknown");
      response = json({ error: "internal_error" }, 500);
    }
    for (const [k, v] of Object.entries(cors)) response.headers.set(k, v);
    return response;
  },
} satisfies ExportedHandler<Env>;

async function handle(route: string, request: Request, env: Env): Promise<Response> {
  switch (route) {
    case "GET /":
    case "GET /status":
      return json({ shared: (await env.QUICK_KV.get(KEY_NAME)) !== null });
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
      return withAdmin(request, env, async () => json({ hasSharedKey: (await env.QUICK_KV.get(KEY_NAME)) !== null }));
    case "PUT /admin/key":
      return withAdmin(request, env, async () => {
        const body = await readJson<{ key?: unknown }>(request);
        if (body === TOO_LARGE) return json({ error: "payload_too_large" }, 413);
        const key = typeof body?.key === "string" ? body.key.trim() : "";
        if (!key || key.length > 512) return json({ error: "invalid_key", message: "Missing or invalid key" }, 400);
        await env.QUICK_KV.put(KEY_NAME, key);
        return json({ ok: true });
      });
    case "DELETE /admin/key":
      return withAdmin(request, env, async () => {
        await env.QUICK_KV.delete(KEY_NAME);
        return json({ ok: true });
      });
    default:
      return json({ error: "not_found" }, 404);
  }
}

// ---------------------------------------------------------------------------
// /chat
// ---------------------------------------------------------------------------

async function handleChat(request: Request, env: Env): Promise<Response> {
  const limit = Number(env.CHAT_RATE_LIMIT ?? "20") || 20;
  if (!(await rateLimit(env, "chat", clientIp(request), limit))) {
    return json({ error: "rate_limited" }, 429, { "Retry-After": "60" });
  }

  const sharedKey = await env.QUICK_KV.get(KEY_NAME);
  if (!sharedKey) return json({ error: "shared_disabled" }, 403);

  const body = await readJson<{ messages?: unknown; model?: unknown }>(request);
  if (body === TOO_LARGE) return json({ error: "payload_too_large" }, 413);
  const messages = sanitizeMessages(body?.messages);
  if (!messages) return json({ error: "invalid_request", message: "messages must be a non-empty array" }, 400);

  const defaultModel = env.DEFAULT_MODEL || "gemini-3.8-flash";
  const allowed = (env.ALLOWED_MODELS ?? "").split(",").map((m) => m.trim()).filter(Boolean);
  let model = typeof body?.model === "string" && body.model.trim() ? body.model.trim() : defaultModel;
  if (allowed.length > 0 && !allowed.includes(model)) model = defaultModel;

  const base = (env.PROVIDER_BASE_URL || "https://generativelanguage.googleapis.com/v1beta/openai").replace(/\/+$/, "");
  let upstream: Response;
  try {
    upstream = await fetch(`${base}/chat/completions`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${sharedKey}`,
        "Content-Type": "application/json",
        Accept: "text/event-stream",
      },
      body: JSON.stringify({ model, messages, stream: true }),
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

  // Stream the SSE body straight through to the client.
  return new Response(upstream.body, {
    status: 200,
    headers: {
      "Content-Type": "text/event-stream; charset=utf-8",
      "Cache-Control": "no-cache, no-transform",
      "X-Accel-Buffering": "no",
    },
  });
}

type ChatMessage = { role: "system" | "user" | "assistant"; content: string };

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
