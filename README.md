# quick

Select text anywhere, press a hotkey, and an AI answer streams into a small overlay in the corner of your screen.

- **Hotkey:** `⌘ ⇧ Space` (macOS) / `Ctrl + Shift + Space` (Windows). You can change it in settings.
- **Overlay:** frameless, always on top, rounded corners and a shadow. It fades in and out, renders markdown, can be dragged and remembers where you put it, closes with `Esc` or ×, has a copy button and can close itself automatically.
- **Two providers** for your own key, picked in Settings → *AI és kulcs*:
  - **OpenAI-compatible** (current default, preset to **Gemini**: base URL `https://generativelanguage.googleapis.com/v1beta/openai/`, model `gemini-2.5-flash`). It uses `Authorization: Bearer` and SSE streaming, and works with OpenAI and others too.
  - **Anthropic native** (Messages API, `x-api-key`, default model `claude-opus-5-5`). It sends `effort: "low"` for fast answers and turns on server-side refusal fallbacks.
  - Each provider has its own keychain entry, so switching providers keeps both keys.
  - To make Anthropic the default again, move `#[default]` to `Anthropic` in `src-tauri/src/settings.rs` (enum `Provider`). Existing installs keep whatever they saved; switch them in settings.
- **Two key modes:**
  - **Saját kulcs** (own key): your API key for the selected provider is stored in the OS keychain, and quick calls the provider directly without going through the backend.
  - **Közös kulcs** (shared key): quick calls the `quick-proxy` Cloudflare Worker, which adds a shared key that is stored only on the server. An admin can switch this key off remotely (the kill switch).
- Runs in the system tray / menu bar and starts hidden there.

It is a normal, visible user-space app built with Tauri v2 (Rust + TypeScript).

---

## Project layout

```
quick/
├─ overlay.html, settings.html     # the two webview pages
├─ src/
│  ├─ shared/api.ts                # typed wrappers for Rust commands
│  ├─ shared/base.css              # design tokens, markdown styles
│  ├─ overlay/                     # overlay UI (streaming, markdown, auto-dismiss)
│  └─ settings/                    # settings UI (General / AI & key / Admin tabs)
├─ src-tauri/
│  ├─ tauri.conf.json              # windows, bundle config (productName "quick")
│  ├─ capabilities/default.json    # webview permissions (minimal)
│  └─ src/
│     ├─ lib.rs        # app wiring: plugins, tray, windows, commands
│     ├─ workflow.rs   # hotkey → capture → resolve key → stream into overlay
│     ├─ capture.rs    # selection capture: copy → read → restore clipboard
│     ├─ hotkey.rs     # global shortcut registration
│     ├─ ai.rs         # OpenAI-compatible streaming client + SSE parser
│     ├─ backend.rs    # quick-proxy client (status + admin API)
│     ├─ secrets.rs    # user API key in the OS keychain (keyring crate)
│     ├─ settings.rs   # non-secret settings (JSON) + BACKEND_URL
│     ├─ overlay.rs    # overlay placement, drag memory, events
│     ├─ tray.rs       # tray icon + menu
│     ├─ commands.rs   # Tauri commands used by the UI
│     ├─ state.rs      # shared state
│     └─ error.rs      # friendly, typed errors
├─ server/                         # Cloudflare Worker "quick-proxy"
│  ├─ src/index.ts
│  └─ wrangler.toml
├─ scripts/gen_icons.py            # regenerates the app + tray icons
└─ .github/workflows/release.yml   # macOS + Windows installers on tag push
```

### How the request is routed

1. If you have saved your own API key for the selected provider, the request goes to `{baseUrl}/chat/completions` (OpenAI-compatible) or `{baseUrl}/v1/messages` (Anthropic) with your key. The backend is not contacted at all.
2. Otherwise the request goes to `{BACKEND_URL}/chat` and the Worker adds the shared key from KV. The Worker speaks OpenAI-compatible only (default: Gemini). When Anthropic is selected but there's no own key, the model name isn't forwarded and the Worker uses its `DEFAULT_MODEL`.
   If the admin has deleted that key, the Worker returns `403 {"error":"shared_disabled"}` and the overlay shows:
   *"A közös hozzáférés ki van kapcsolva — adj meg saját API-kulcsot a beállításokban."*

### Security notes

- Your own API key is kept only in macOS Keychain / Windows Credential Manager. quick never writes it to disk, never logs it, and never sends it back to the UI.
- The shared key and the admin password exist only on the Worker. The desktop app contains just the Worker's public URL.
- The admin session token lives only in the app's memory. It expires after 30 minutes and becomes invalid immediately if the admin password changes.

---

## Prerequisites

- **Node.js** 20 or newer
- **Rust** stable (`rustup`). If `cargo` isn't found, add `~/.cargo/bin` to your `PATH`.
- **macOS:** Xcode Command Line Tools (`xcode-select --install`)
- **Windows:** Microsoft C++ Build Tools and WebView2 (WebView2 is preinstalled on Windows 11)

## Setup and run (development)

```bash
npm install
```

```bash
npm run tauri dev
```

The settings window opens on the first run. After that, quick starts hidden in the menu bar / tray.

**macOS permission:** to copy the selection, quick sends a synthetic `⌘C` keystroke, and macOS only allows that for apps with the Accessibility permission. On the first hotkey press, grant it under
**System Settings → Privacy & Security → Accessibility**. In dev mode the entry is your terminal app (or `quick`). Restart quick after granting it.

### Point the app at your backend

Once the Worker is deployed (see below), set its URL in one of two ways:

- at build time: `QUICK_BACKEND_URL=https://quick-proxy.<you>.workers.dev npm run tauri dev`, or
- permanently: edit the fallback `BACKEND_URL` in `src-tauri/src/settings.rs`.

## Build (local, macOS)

```bash
npm run build:mac
```

The output is written to `src-tauri/target/release/bundle/` (`macos/quick.app` and `dmg/quick_<version>_aarch64.dmg`).

`build:mac` runs `tauri build --bundles app,dmg` with `CI=true`. That skips the Finder AppleScript step that arranges the DMG window. On a desktop, that step can hang indefinitely on a Finder/Automation permission prompt or a stale mounted volume. The DMG still installs normally; it just opens as a plain window. If an earlier build was interrupted, first eject any leftover `dmg.*` volume in Finder (or with `hdiutil info` / `diskutil eject`).

Other useful commands:

```bash
npm run typecheck
```

```bash
cd src-tauri && cargo test
```

```bash
npm run icons
```

`npm run icons` regenerates the icons and needs Python with Pillow.

---

## Backend: deploy the `quick-proxy` Worker

Run these from `server/`. You need a (free) Cloudflare account.

```bash
cd server && npm install
```

```bash
npx wrangler login
```

1. **Create the KV namespace** and paste the printed `id` into `wrangler.toml` (replace `REPLACE_WITH_YOUR_KV_NAMESPACE_ID`):

   ```bash
   npx wrangler kv namespace create QUICK_KV
   ```

2. **Set the admin password as a Worker secret.** It is never stored in the repo or the client. The username is `admin`. When prompted, enter `gyoradminapp` (or something stronger):

   ```bash
   npx wrangler secret put ADMIN_PASSWORD
   ```

3. **Optional:** edit `[vars]` in `wrangler.toml` to set `PROVIDER_BASE_URL` (default: Gemini's OpenAI-compatible endpoint, so the shared key must be a Gemini key), `DEFAULT_MODEL` (default `gemini-2.5-flash`), `ALLOWED_MODELS` (restricts which models the shared key may use) and `CHAT_RATE_LIMIT` (requests per minute per IP).

4. **Deploy:**

   ```bash
   npx wrangler deploy
   ```

   Wrangler prints the URL, for example `https://quick-proxy.<you>.workers.dev`. Put it into the app as described above.

5. **Set the shared key.** Open quick → **Admin** tab, log in as `admin` with your password, paste the key and click *Közös kulcs mentése*. To shut off shared access for everyone immediately, click **Közös kulcs törlése / kikapcsolása**.

### Worker API

| Method & path | Auth | Description |
|---|---|---|
| `GET /status` | — | `{ shared: boolean }` (used for the mode badge) |
| `POST /chat` | — | `{ messages, model }` → SSE stream; `403 {error:"shared_disabled"}` if no key; `429` when rate-limited |
| `POST /admin/login` | — | `{ username, password }` → `{ token, expiresIn }` (5 attempts/min/IP) |
| `GET /admin/status` | Bearer | `{ sharedKeySet }` |
| `PUT /admin/key` | Bearer | `{ key }` → stores `master_api_key` in KV |
| `DELETE /admin/key` | Bearer | deletes `master_api_key` (kill switch) |

### Run the Worker locally

```bash
cp .dev.vars.example .dev.vars
```

```bash
npm run dev
```

Local KV is simulated by wrangler. To build the app against the local Worker, use `QUICK_BACKEND_URL=http://localhost:8787 npm run tauri dev`.

Rate limiting is basic: a fixed window per Worker isolate. For strict global limits, also add a Cloudflare WAF rate-limiting rule for `/chat`.

---

## Releases (macOS + Windows via GitHub Actions)

`.github/workflows/release.yml` uses `tauri-apps/tauri-action`. When you push a `v*` tag, it builds:

- macOS `.dmg` (Apple Silicon and Intel)
- Windows `.msi` and NSIS `-setup.exe`

It then attaches them to a **draft** GitHub Release. The builds are unsigned.

One-time setup: push the repo to GitHub. Then, under **Settings → Secrets and variables → Actions → Variables**, add `QUICK_BACKEND_URL` set to your Worker URL so the CI builds include it.

To make a release:

1. Bump `version` in `package.json`, `src-tauri/tauri.conf.json` and `src-tauri/Cargo.toml`.
2. Commit, tag and push:

   ```bash
   git commit -am "Release v0.1.0"
   ```

   ```bash
   git tag v0.1.0
   ```

   ```bash
   git push origin main --tags
   ```

3. Watch the **Actions** tab. When the job finishes, open **Releases**, check the draft and publish it.

Opening the unsigned builds:

- **macOS:** the first time, right-click quick.app → Open. If macOS still blocks it, run `xattr -dr com.apple.quarantine /Applications/quick.app`.
- **Windows:** on the SmartScreen warning, click "More info" → "Run anyway".

---

## Troubleshooting

| Symptom | Fix |
|---|---|
| "Nincs kijelölt szöveg" even though text is selected | macOS: grant the Accessibility permission (see above) and restart quick. Some apps (e.g. password fields, some terminals) block copying. |
| Hotkey does nothing | Another app may already use that shortcut. Pick a different one in settings; quick shows an error if registration fails. |
| "A quick szerver jelenleg nem érhető el" | `BACKEND_URL` isn't set or the Worker isn't deployed. Saving your own API key still works. |
| Clipboard image lost | quick restores text and images. Other formats (e.g. files copied in Finder) can't be restored. |
