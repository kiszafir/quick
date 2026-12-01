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
 *   GET    /admin/status   Bearer  → { sharedKeySet }
 *   PUT    /admin/key      Bearer  { key } → store shared key
 *   DELETE /admin/key      Bearer  → delete shared key (KILL SWITCH)
 */

export interface Env {
  QUICK_KV: KVNamespace;
  /** Worker secret: `wrangler secret put ADMIN_PASSWORD`. */
  ADMIN_PASSWORD?: string;
  ADMIN_USERNAME?: string;
  /** OpenAI-compatible base URL, e.g. https://api.openai.com/v1 */
  PROVIDER_BASE_URL?: string;
  DEFAULT_MODEL?: string;
  /** Optional comma-separated allow-list; other models fall back to DEFAULT_MODEL. */
  ALLOWED_MODELS?: string;
  /** Requests per minute per IP for /chat. */
  CHAT_RATE_LIMIT?: string;
}

const KEY_NAME = "master_api_key";
const SESSION_TTL_SECONDS = 30 * 60; // admin sessions last 30 minutes
const MAX_BODY_BYTES = 64 * 1024;
const MAX_MESSAGES = 20;

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    if (request.method === "OPTIONS") return new Response(null, { status: 204, headers: CORS });

    const url = new URL(request.url);
    const route = `${request.method} ${url.pathname.replace(/\/+$/, "") || "/"}`;

    try {
      switch (route) {
        case "GET /":
        case "GET /status":
          return json({ shared: (await env.QUICK_KV.get(KEY_NAME)) !== null });
        case "POST /chat":
          return await handleChat(request, env);
        case "POST /admin/login":
          return await handleLogin(request, env);
        case "GET /admin/status":
          return await withAdmin(request, env, async () =>
            json({ sharedKeySet: (await env.QUICK_KV.get(KEY_NAME)) !== null }),
          );
        case "PUT /admin/key":
          return await withAdmin(request, env, async () => {
            const body = await readJson<{ key?: unknown }>(request);
            const key = typeof body?.key === "string" ? body.key.trim() : "";
            if (!key || key.length > 512) return json({ error: "invalid_key", message: "Missing or invalid key" }, 400);
            await env.QUICK_KV.put(KEY_NAME, key);
            return json({ ok: true });
          });
        case "DELETE /admin/key":
          return await withAdmin(request, env, async () => {
            await env.QUICK_KV.delete(KEY_NAME);
            return json({ ok: true });
          });
        default:
          return json({ error: "not_found" }, 404);
      }
    } catch (err) {
      // Never leak internals (or secrets) in error responses.
      console.error("unhandled error", err instanceof Error ? err.message : "unknown");
      return json({ error: "internal_error" }, 500);
    }
  },
} satisfies ExportedHandler<Env>;

// ---------------------------------------------------------------------------
// /chat
// ---------------------------------------------------------------------------

async function handleChat(request: Request, env: Env): Promise<Response> {
  const limit = Number(env.CHAT_RATE_LIMIT ?? "20") || 20;
  if (!rateLimit(`chat:${clientIp(request)}`, limit, 60_000)) {
    return json({ error: "rate_limited" }, 429, { "Retry-After": "60" });
  }

  const sharedKey = await env.QUICK_KV.get(KEY_NAME);
  if (!sharedKey) return json({ error: "shared_disabled" }, 403);

  const body = await readJson<{ messages?: unknown; model?: unknown }>(request);
  const messages = sanitizeMessages(body?.messages);
  if (!messages) return json({ error: "invalid_request", message: "messages must be a non-empty array" }, 400);

  const defaultModel = env.DEFAULT_MODEL || "gemini-2.5-flash";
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
    // Pass the provider's status through but not its raw body (it may echo
    // request details). 401 from the provider means the SHARED key is bad,
    // which is a server problem from the client's point of view.
    const status = upstream.status === 429 ? 429 : 502;
    let message = `Provider error ${upstream.status}`;
    try {
      const err = (await upstream.json()) as { error?: { message?: string } };
      if (err?.error?.message && upstream.status !== 401) message = err.error.message.slice(0, 200);
    } catch {
      /* ignore */
    }
    return json({ error: status === 429 ? "rate_limited" : "upstream_error", message }, status);
  }

  // Stream the SSE body straight through to the client.
  return new Response(upstream.body, {
    status: 200,
    headers: {
      ...CORS,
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
// Admin auth: stateless HMAC-signed session tokens.
// Token = base64url(payload) "." base64url(HMAC-SHA256(payload)), where the
// HMAC key is derived from ADMIN_PASSWORD — changing the password instantly
// invalidates every session.
// ---------------------------------------------------------------------------

async function handleLogin(request: Request, env: Env): Promise<Response> {
  if (!rateLimit(`login:${clientIp(request)}`, 5, 60_000)) {
    return json({ error: "rate_limited" }, 429, { "Retry-After": "60" });
  }
  if (!env.ADMIN_PASSWORD) {
    return json({ error: "misconfigured", message: "ADMIN_PASSWORD secret is not set" }, 503);
  }
  const body = await readJson<{ username?: unknown; password?: unknown }>(request);
  const username = typeof body?.username === "string" ? body.username : "";
  const password = typeof body?.password === "string" ? body.password : "";
  const expectedUser = env.ADMIN_USERNAME || "admin";

  // Compare HMAC digests so the comparison time doesn't reveal the password.
  const [a, b, c, d] = await Promise.all([
    hmac(env, `cmp:${username}`),
    hmac(env, `cmp:${expectedUser}`),
    hmac(env, `cmp:${password}`),
    hmac(env, `cmp:${env.ADMIN_PASSWORD}`),
  ]);
  const ok = timingSafeEqual(a, b) & timingSafeEqual(c, d);
  if (!ok) return json({ error: "invalid_credentials" }, 401);

  const payload = b64url(new TextEncoder().encode(JSON.stringify({ sub: expectedUser, exp: nowSeconds() + SESSION_TTL_SECONDS })));
  const sig = b64url(await hmac(env, `session:${payload}`));
  return json({ token: `${payload}.${sig}`, expiresIn: SESSION_TTL_SECONDS });
}

async function withAdmin(request: Request, env: Env, handler: () => Promise<Response>): Promise<Response> {
  if (!env.ADMIN_PASSWORD) return json({ error: "misconfigured" }, 503);
  const token = (request.headers.get("Authorization") ?? "").replace(/^Bearer\s+/i, "");
  const [payload, sig] = token.split(".");
  if (!payload || !sig) return json({ error: "unauthorized" }, 401);

  const expected = await hmac(env, `session:${payload}`);
  let given: Uint8Array;
  try {
    given = fromB64url(sig);
  } catch {
    return json({ error: "unauthorized" }, 401);
  }
  if (!timingSafeEqual(expected, given)) return json({ error: "unauthorized" }, 401);

  try {
    const { exp } = JSON.parse(new TextDecoder().decode(fromB64url(payload))) as { exp: number };
    if (typeof exp !== "number" || exp < nowSeconds()) return json({ error: "unauthorized" }, 401);
  } catch {
    return json({ error: "unauthorized" }, 401);
  }
  return handler();
}

const keyCache = new Map<string, Promise<CryptoKey>>();

async function hmac(env: Env, message: string): Promise<Uint8Array> {
  const secret = `quick-proxy:${env.ADMIN_PASSWORD}`;
  let key = keyCache.get(secret);
  if (!key) {
    key = crypto.subtle.importKey("raw", new TextEncoder().encode(secret), { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
    keyCache.clear();
    keyCache.set(secret, key);
  }
  const sig = await crypto.subtle.sign("HMAC", await key, new TextEncoder().encode(message));
  return new Uint8Array(sig);
}

function timingSafeEqual(a: Uint8Array, b: Uint8Array): 0 | 1 {
  if (a.length !== b.length) return 0;
  let diff = 0;
  for (let i = 0; i < a.length; i++) diff |= a[i] ^ b[i];
  return diff === 0 ? 1 : 0;
}

// ---------------------------------------------------------------------------
// Basic per-IP rate limiting (fixed window, per Worker isolate).
// Good enough to stop casual abuse; for strict global limits add Cloudflare's
// Rate Limiting rules or the `ratelimits` binding (see README).
// ---------------------------------------------------------------------------

const buckets = new Map<string, { count: number; resetAt: number }>();

function rateLimit(key: string, limit: number, windowMs: number): boolean {
  const now = Date.now();
  if (buckets.size > 10_000) {
    for (const [k, v] of buckets) if (v.resetAt <= now) buckets.delete(k);
  }
  const bucket = buckets.get(key);
  if (!bucket || bucket.resetAt <= now) {
    buckets.set(key, { count: 1, resetAt: now + windowMs });
    return true;
  }
  bucket.count++;
  return bucket.count <= limit;
}

function clientIp(request: Request): string {
  return request.headers.get("CF-Connecting-IP") ?? "unknown";
}

// ---------------------------------------------------------------------------
// Utilities
// ---------------------------------------------------------------------------

const CORS: Record<string, string> = {
  "Access-Control-Allow-Origin": "*",
  "Access-Control-Allow-Methods": "GET, POST, PUT, DELETE, OPTIONS",
  "Access-Control-Allow-Headers": "Content-Type, Authorization",
};

function json(data: unknown, status = 200, extra: Record<string, string> = {}): Response {
  return new Response(JSON.stringify(data), {
    status,
    headers: { ...CORS, "Content-Type": "application/json; charset=utf-8", ...extra },
  });
}

async function readJson<T>(request: Request): Promise<T | null> {
  const length = Number(request.headers.get("Content-Length") ?? "0");
  if (length > MAX_BODY_BYTES) return null;
  try {
    const text = await request.text();
    if (text.length > MAX_BODY_BYTES) return null;
    return JSON.parse(text) as T;
  } catch {
    return null;
  }
}

function nowSeconds(): number {
  return Math.floor(Date.now() / 1000);
}

function b64url(bytes: Uint8Array): string {
  let s = "";
  for (const b of bytes) s += String.fromCharCode(b);
  return btoa(s).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function fromB64url(s: string): Uint8Array {
  const bin = atob(s.replace(/-/g, "+").replace(/_/g, "/") + "===".slice((s.length + 3) % 4));
  return Uint8Array.from(bin, (c) => c.charCodeAt(0));
}
