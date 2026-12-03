# quick-proxy (Cloudflare Worker)

This Worker lets quick users who have **no API key of their own** use a shared key. An admin can switch that key off for everyone at any moment (the kill switch).

- The shared key lives **only** in Workers KV (`QUICK_KV` → `master_api_key`). It never ships in the desktop app and no endpoint returns it.
- The admin password is a **Worker secret** (`ADMIN_PASSWORD`). The client never sees or checks it.
- Users who have their own key never touch this Worker. The kill switch doesn't affect them.

Two shared keys can be stored at the same time:

- **OpenAI-compatible** (any `/chat/completions` API; default Gemini, `gemini-3.8-flash`)
- **Claude (Anthropic)**, via the native Messages API (default `claude-opus-5-5`)

The admin chooses which provider is **active**. `/chat` uses the active provider's key and the model saved for it. If the active provider has no key, shared access is off. Whichever provider answers, `/chat` returns an OpenAI-style SSE stream (Claude's stream is translated in the Worker), so every app version can read it.

---

## Deploy

You need Node.js 20+ and a free Cloudflare account. Run everything from this `server/` folder.

1. **Install dependencies and log in:**

   ```bash
   npm install
   ```

   ```bash
   npx wrangler login
   ```

2. **Create the KV namespace:**

   ```bash
   npx wrangler kv namespace create QUICK_KV
   ```

   Copy the printed `id` into `wrangler.toml`, replacing `REPLACE_WITH_YOUR_KV_NAMESPACE_ID`.

3. **Set the admin password** (username is `admin`). When prompted, enter `gyoradminapp`, or preferably something stronger:

   ```bash
   npx wrangler secret put ADMIN_PASSWORD
   ```

4. **Optional: review `[vars]` in `wrangler.toml`.**

   | Variable | Default | Meaning |
   |---|---|---|
   | `ADMIN_USERNAME` | `admin` | Admin login name |
   | `PROVIDER_BASE_URL` | `https://generativelanguage.googleapis.com/v1beta/openai` | Default OpenAI-compatible endpoint |
   | `DEFAULT_MODEL` | `gemini-3.8-flash` | Default OpenAI-compatible model |
   | `ANTHROPIC_MODEL` | `claude-opus-5-5` | Default Claude model |
   | `CHAT_RATE_LIMIT` | `20` | `/chat` requests per minute per IP |

5. **Deploy:**

   ```bash
   npx wrangler deploy
   ```

   Wrangler prints the Worker URL, e.g. `https://quick-proxy.<your-subdomain>.workers.dev`.

6. **Point the app at it.** Set `QUICK_BACKEND_URL` when building the app, or edit the fallback `BACKEND_URL` in `src-tauri/src/settings.rs`. For GitHub release builds, add it as an Actions variable. The root README has the details.

   The three provider values above are only defaults. Whatever the admin saves on the Admin tab (active provider, base URL, models) is stored in KV and wins.

7. **Set the shared key(s).** In quick, open **Settings → Admin** and log in as `admin`. Paste a Claude key and/or an OpenAI-compatible key into its card and click *Mentés*, then pick the **active** provider at the top.

To check it, the status endpoint should return `{"shared":true}`:

```bash
curl https://quick-proxy.<your-subdomain>.workers.dev/status
```

### Kill switch

Use either of these:

- **In the app:** Settings → Admin → **Közös kulcsok törlése / kikapcsolása** (deletes both keys)
- **From a terminal** (run for each key that is set):

  ```bash
  npx wrangler kv key delete master_api_key --binding QUICK_KV --remote
  ```

  ```bash
  npx wrangler kv key delete master_api_key_anthropic --binding QUICK_KV --remote
  ```

From then on `/chat` returns `403 {"error":"shared_disabled"}`. The app shows *"A közös hozzáférés ki van kapcsolva — adj meg saját API-kulcsot a beállításokban."* and its status chip reads *Közös kulcs kikapcsolva*.

### Change the admin password

Run `npx wrangler secret put ADMIN_PASSWORD` again. Existing sessions stay valid until they expire (at most 30 minutes). To end them immediately, delete the `session:*` keys in the KV dashboard.

---

## API

| Method & path | Auth | Request | Response |
|---|---|---|---|
| `GET /status` | — | — | `{ shared: boolean, provider }` |
| `POST /chat` | — | `{ messages }` (OpenAI chat format; a `model` field is ignored, the admin sets the model) | OpenAI-style SSE stream (`text/event-stream`). `403 {error:"shared_disabled"}` if no shared key; `429` if rate-limited; `413` if the body is over 64 KB |
| `POST /admin/login` | — | `{ username, password }` | `{ token, expiresIn: 1800 }`. `401` on bad credentials; `429` after 5 attempts/min/IP |
| `POST /admin/logout` | Bearer | — | `{ ok: true }` (deletes the session) |
| `GET /admin/status` | Bearer | — | `{ hasSharedKey, provider, keys: { "openai-compatible", anthropic }, openaiBaseUrl, openaiModel, anthropicModel }`. `hasSharedKey` is true when the active provider has a key |
| `PUT /admin/key` | Bearer | `{ key, provider? }` (`provider`: `"anthropic"` or `"openai-compatible"`, the default) | the new status; stores that provider's key |
| `PUT /admin/config` | Bearer | any of `{ provider, openaiBaseUrl, openaiModel, anthropicModel }` | the new status; `provider` sets the active one. The base URL must be `https://` |
| `DELETE /admin/key` | Bearer | optional `?provider=…` | the new status; deletes that provider's key, or **all keys** without the parameter (kill switch) |

### KV layout

| Key | Value | Lifetime |
|---|---|---|
| `master_api_key` | the shared OpenAI-compatible key | until deleted |
| `master_api_key_anthropic` | the shared Claude (Anthropic) key | until deleted |
| `shared_config` | JSON: active provider, base URL, models | until changed |
| `session:<sha256(token)>` | `{ sub, createdAt }` | 30 min (KV TTL) |
| `rl:<chat\|login>:<ip>:<minute>` | request counter | 2 min (KV TTL) |

Session keys are SHA-256 hashes of the tokens, so reading KV never reveals a token you could use.

### Hardening

- **Per-IP rate limiting** counted in KV: one counter per IP per minute, for `/chat` and `/admin/login`. KV is eventually consistent and has no atomic increment, so the limit is approximate. That's enough to stop abuse of the shared key.
  - Each counted request is one KV write, and the free plan allows **1,000 KV writes per day**. For heavier use, switch to the paid plan or add a Cloudflare WAF rate-limiting rule.
- Request bodies over **64 KB** are rejected (`413`), and at most 20 messages are allowed per request.
- **CORS** is allowed only for the quick webview origins (`tauri://localhost`, `http://tauri.localhost`, `https://tauri.localhost`, `http://localhost:1420`). The desktop app itself calls the Worker from Rust, which sends no Origin.
- The Worker never logs the shared key, admin tokens or message contents. Errors log only a generic name.
- Provider error bodies are not passed through as-is. Only a short message is returned, and none for 401/403, since those concern the shared key.

---

## Local development

```bash
cp .dev.vars.example .dev.vars
```

```bash
npm run dev
```

The second command serves the Worker on http://localhost:8787 with a simulated local KV. To use it from the app, start the app with `QUICK_BACKEND_URL=http://localhost:8787 npm run tauri dev` from the project root.

To typecheck:

```bash
npm run typecheck
```
