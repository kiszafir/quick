# quick

Select text anywhere, press a hotkey, and an AI answer streams into a small overlay in the corner of your screen.

- **Hotkey:** `⌘ ⇧ Space` (macOS) / `Ctrl + Shift + Space` (Windows). You can change it in settings.
- **Overlay:** a small popup (340 px wide) that sizes itself to the answer, from one line up to 420 px tall, then scrolls. It shows only the answer (markdown), a tiny copy button and ×. It fades in and out, can be dragged by its edge and remembers where you put it, and can close itself automatically.
  - It never takes keyboard focus, so the app you're working in stays active.
  - While it's visible, `Esc` is caught globally and only closes it.
  - Mode and provider status are shown in Settings only.
- **Long selections:** anything over 12,000 characters is cut to the first 12,000. The model is told it was cut, and the overlay shows a warning.
- **Two providers** for your own key, picked in Settings → *AI és kulcs*:
  - **OpenAI-compatible** (current default, preset to **Gemini**: base URL `https://generativelanguage.googleapis.com/v1beta/openai/`, model `gemini-3.8-flash`). It uses `Authorization: Bearer` and SSE streaming, and works with OpenAI and others too. The base URL field appears only in this mode.
  - **Anthropic native** (Messages API at `https://api.anthropic.com/v1/messages`, `x-api-key`, `anthropic-version: 2026-10-21`, default model `claude-opus-5-5`). It sends `effort: "low"` for fast answers and turns on server-side refusal fallbacks.
  - Each provider has its own keychain entry, so switching providers keeps both keys.
  - To make Anthropic the default again, move `#[default]` to `Anthropic` in `src-tauri/src/settings.rs` (enum `Provider`). Existing installs keep whatever they saved; switch them in settings.
- **Two key modes:**
  - **Saját kulcs** (own key): your API key for the selected provider is stored in the OS keychain, and quick calls the provider directly without going through the backend.
  - **Közös kulcs** (shared key): quick calls the `quick-proxy` Cloudflare Worker, which adds a shared key that is stored only on the server.
    - The admin can store **two** shared keys, a **Claude (Anthropic)** key and an **OpenAI-compatible** key (e.g. Gemini), and picks which provider is **active** on the Admin tab. Shared requests use the active provider's key and the model set there.
    - If the active provider has no key, shared access is off. The kill switch deletes both keys.
- Runs in the system tray / menu bar and starts hidden there.

It is a normal, visible user-space app built with Tauri v2 (Rust + TypeScript).

---

## Installing quick (downloaded release)

Download the installer for your computer from the repo's **Releases** page. File names follow the pattern `quick_<version>_<arch>.<ext>`:

| Platform | File |
|---|---|
| macOS, Apple Silicon (M1/M2/M3/M4…) | `quick_<version>_aarch64.dmg` |
| macOS, Intel | `quick_<version>_x64.dmg` |
| Windows | `quick_<version>_x64-setup.exe` or `quick_<version>_x64_en-US.msi` |

### macOS

> **"quick is damaged and can't be opened"?** The file is **not** corrupted. This is macOS **Gatekeeper** blocking a downloaded app that isn't notarized by Apple. quick is free and isn't signed with a paid Apple Developer certificate (its releases are only *ad-hoc* signed). Downloads are marked as "quarantined", and clearing that mark fixes it.

**Easiest — one command (clean reinstall).** Paste this into **Terminal**:

```bash
curl -fsSL https://github.com/kiszafir/quick/releases/latest/download/install-quick-macos.sh | bash
```

It always installs the **newest** release, and does everything in one go:
- quits quick if it's running
- deletes earlier copies: `quick.app` in Applications (and `~/Applications`) and old `quick_*.dmg` files in Downloads
- downloads the right `.dmg` for your Mac and clears its quarantine
- installs quick into Applications, clears the app's quarantine and opens it

Your settings and the API key saved in the keychain are kept. To only remove quick, run it with `--uninstall`:

```bash
curl -fsSL https://github.com/kiszafir/quick/releases/latest/download/install-quick-macos.sh | bash -s -- --uninstall
```

**Already downloaded the `.dmg`? — karantén-feloldó szkript:** every release also includes [`fix-quarantine-macos.sh`](scripts/fix-quarantine-macos.sh). Download it next to the `.dmg`, then run:

```bash
bash ~/Downloads/fix-quarantine-macos.sh
```

The script does the following:
- finds the newest `quick_<version>_<arch>.dmg` for your Mac in Downloads (Apple Silicon: `aarch64`, Intel: `x64`)
- clears its quarantine
- installs quick into Applications, replacing an older copy and quitting quick first if it's running
- clears the app's quarantine and opens quick

Options:
- `bash ~/Downloads/fix-quarantine-macos.sh /path/to/quick_<version>_<arch>.dmg` uses a specific file.
- `… --app-only` only clears the quarantine of an already installed `/Applications/quick.app`.

Run it with `bash …` as shown: that works even though the script itself was downloaded. It doesn't need an administrator password unless `/Applications` isn't writable for you.

**Or by hand:**

**1. Before opening the disk image**, run this in **Terminal**. The example is version 0.1.0 on Apple Silicon:

```bash
xattr -d com.apple.quarantine ~/Downloads/quick_0.1.2_aarch64.dmg
open ~/Downloads/quick_0.1.2_aarch64.dmg
```

**Intel Mac:** use the `x64` file instead, e.g. `~/Downloads/quick_0.1.2_x64.dmg`. For other versions, replace `0.1.0` with the version you downloaded. If you saved the file somewhere other than `~/Downloads`, use that path.

**2.** Drag **quick** into **Applications**.

**3. After dragging it to Applications**, clear the quarantine on the app as well:

```bash
xattr -dr com.apple.quarantine /Applications/quick.app
```

Now open quick from Applications. It lives in the menu bar. On first use, allow it under **System Settings → Privacy & Security → Accessibility** so it can copy your selected text. If macOS still refuses to open it, go to **System Settings → Privacy & Security**, scroll down, and click **Open Anyway**.

### Windows

Run the `-setup.exe` or `.msi`. If SmartScreen warns about an unrecognised app, click **More info → Run anyway**. The build is unsigned.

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
│     ├─ permissions.rs # macOS Accessibility check + system prompt
│     ├─ hotkey.rs     # global shortcut registration
│     ├─ ai.rs         # streaming client: OpenAI-compatible + Anthropic native
│     ├─ backend.rs    # quick-proxy client (status + admin API)
│     ├─ secrets.rs    # user API keys in the OS keychain (keyring crate)
│     ├─ settings.rs   # non-secret settings (tauri-plugin-store) + BACKEND_URL
│     ├─ overlay.rs    # overlay placement, drag memory, events
│     ├─ tray.rs       # tray icon + menu
│     ├─ commands.rs   # Tauri commands used by the UI
│     ├─ state.rs      # shared state
│     └─ error.rs      # friendly, typed errors
├─ server/                         # Cloudflare Worker "quick-proxy"
│  ├─ src/index.ts
│  ├─ wrangler.toml
│  └─ README.md                    # Worker deploy steps, API, KV layout
├─ scripts/gen_icons.py            # regenerates the app + tray icons
└─ .github/workflows/release.yml   # macOS + Windows installers on tag push
```

### How the request is routed

1. If you have saved your own API key for the selected provider, the request goes to `{baseUrl}/chat/completions` (OpenAI-compatible) or `https://api.anthropic.com/v1/messages` (Anthropic) with your key. The backend is not contacted at all.
2. Otherwise the request goes to `{BACKEND_URL}/chat`. The Worker uses the **active shared provider** the admin selected: it calls either the OpenAI-compatible endpoint or Anthropic's Messages API with that provider's key from KV, using the model the admin set. The app always gets back the same OpenAI-style stream (the Worker translates Claude's), so the app's own provider setting doesn't matter in shared mode.
   If the admin has deleted that key, the Worker returns `403 {"error":"shared_disabled"}` and the overlay shows:
   *"A közös hozzáférés ki van kapcsolva — adj meg saját API-kulcsot a beállításokban."*

### Security notes

- Your own API key is kept only in macOS Keychain / Windows Credential Manager. quick never writes it to disk, never logs it, and never sends it back to the UI.
- The shared key and the admin password exist only on the Worker. The desktop app contains just the Worker's public URL.
- Non-secret settings are saved with `tauri-plugin-store` (`settings.json` in the app data folder). API keys are never written there.
- The admin session token lives only in the app's memory. On the Worker it's stored in KV, as a hash, with a 30-minute lifetime. Logging out deletes it.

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

**macOS permission:** to copy the selection, quick sends a synthetic `⌘C` keystroke, and macOS only allows that for apps with the Accessibility permission. quick checks for it:

- If it's missing, the **General** tab shows a banner, and pressing the hotkey shows a message in the overlay.
- Both have a button that brings up the system prompt and opens **System Settings → Privacy & Security → Accessibility**.
- Turn quick on there. In dev mode (`npm run tauri dev`) the entry is your **terminal app** instead.
- The banner rechecks whenever the settings window regains focus. If capture still fails afterwards, restart quick.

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

## Backend: the `quick-proxy` Worker

The full deploy steps, API reference, KV layout and hardening notes are in **[server/README.md](server/README.md)**. In short:

```bash
cd server && npm install && npx wrangler login
```

```bash
npx wrangler kv namespace create QUICK_KV
```

Paste the printed id into `server/wrangler.toml`, then:

```bash
npx wrangler secret put ADMIN_PASSWORD
```

```bash
npx wrangler deploy
```

Then put the printed Worker URL into the app (see *Point the app at your backend* above). In quick, open **Settings → Admin** and log in as `admin`. There you can:

- paste a **Claude (Anthropic)** key and/or an **OpenAI-compatible** key (e.g. Gemini), each with its model (and base URL for OpenAI-compatible), and click *Mentés*
- choose the **active** provider with the switch at the top; shared requests use that one
- delete a single key with *Kulcs törlése*, or everything with **Közös kulcsok törlése / kikapcsolása** (the kill switch)

---

## Releases (macOS + Windows via GitHub Actions)

When you push a `v*` tag, `.github/workflows/release.yml` does three things:

1. **Creates one draft release.** First it checks that the tag matches `version` in `src-tauri/tauri.conf.json`, and fails early if you forgot to bump it. The text comes from **[.github/release-notes.md](.github/release-notes.md)**, a reusable template whose `{{TAG}}` and `{{VERSION}}` placeholders are filled in automatically. Edit the template to change the text for future releases, or edit the draft on GitHub to add "What's new".
2. **Builds macOS (Apple Silicon + Intel).**
   - `npx tauri build --bundles app` builds `quick.app`.
   - [`scripts/package-macos.sh`](scripts/package-macos.sh) then **ad-hoc signs** it with `codesign --deep --force --sign -`, verifies the signature, and builds `quick_<version>_aarch64.dmg` / `quick_<version>_x64.dmg` from the signed app.
   - The `.dmg` files are uploaded to the release, together with `scripts/fix-quarantine-macos.sh`, the one-step quarantine fix for users.
3. **Builds Windows** with `tauri-apps/tauri-action`, producing `quick_<version>_x64-setup.exe` and `quick_<version>_x64_en-US.msi`, uploaded to the same release.

**About the macOS signing:** ad-hoc signing (`--sign -`) gives the app a valid code signature for free, with no Apple Developer account. It is **not notarization**:
- Without a valid signature, a downloaded app is often reported as "damaged". With one, that's much less likely.
- Gatekeeper still can't verify who made the app, so first-time users clear the download quarantine with `xattr` (see *Installing quick* above).
- Getting rid of that step entirely would need a paid Apple Developer ID certificate and notarization.

The Windows builds are unsigned. You can test the macOS packaging locally:

```bash
npx tauri build --target aarch64-apple-darwin --bundles app && scripts/package-macos.sh aarch64-apple-darwin
```

One-time setup: push the repo to GitHub. Optionally, add `QUICK_BACKEND_URL` under **Settings → Secrets and variables → Actions → Variables**; otherwise the URL in `src-tauri/src/settings.rs` is used.

To make a release:

1. Bump `version` in `package.json`, `src-tauri/tauri.conf.json` and `src-tauri/Cargo.toml`. Use the same number everywhere; the tag must be `v` + that version.
2. Commit, tag and push (example for 0.2.0):

   ```bash
   git commit -am "Release v0.2.0"
   ```

   ```bash
   git tag v0.2.0
   ```

   ```bash
   git push origin main --tags
   ```

3. Watch the **Actions** tab. When all jobs finish, open **Releases**, check the draft (notes and four installers) and publish it.

---

## Debugging requests (terminal log)

Every request is logged to the terminal running `npm run tauri dev`, prefixed with `[quick]`. **API keys and selected text are never logged.** A successful request looks like this:

```
[quick] hotkey pressed → capturing selection
[quick] selection captured: 214 chars
[quick] settings in use → provider: OpenAI-compatible | base URL: https://generativelanguage.googleapis.com/v1beta/openai | model: gemini-3.8-flash
[quick] own OpenAI-compatible key: found in keychain (39 chars) → calling the provider directly
[quick] → POST https://generativelanguage.googleapis.com/v1beta/openai/chat/completions | OpenAI-compatible, Authorization: Bearer <own key> | model: gemini-3.8-flash | messages: 2 | stream: true
[quick] ← HTTP 200 | content-type: text/event-stream | 912 ms
[quick] ✓ stream finished | 14 text chunks | 380 chars | 2310 ms
```

On failure, the log shows the HTTP status, the provider's error body (`✗ error body: …`) and the exact message shown in the overlay. These lines tell you which kind of failure it is:

- `request failed before any response`: a network, DNS or TLS problem.
- `keychain error`: macOS refused access to the saved key.
- `the shared backend URL is still the placeholder`: no own key was found for the selected provider.

**Test connection** (Settings → *AI és kulcs*) sends the same kind of streaming request through the same code. It shows the URL, the model, the time taken, and either the model's reply or the exact error. It writes the same log lines.

To check the Gemini request without the app, run:

```bash
cd src-tauri && QUICK_TEST_GEMINI_KEY=<your key> cargo test live_gemini -- --ignored --nocapture
```

Without the variable, it uses a fake key and should print Gemini's own "Please pass a valid API key" error.

---

## Troubleshooting

| Symptom | Fix |
|---|---|
| "Nincs kijelölt szöveg" even though text is selected | Some apps block copying (e.g. password fields, some terminals). If the overlay instead asks for the Accessibility permission, use its button, turn quick (or your terminal, in dev mode) on, and try again. |
| Choosing a hotkey | Any single modifier plus a key works: ⌘Space, ⌃Q, ⌥K, ⇧⌘Space, and so on. F1–F24 also work alone or with ⇧. Click the field and press the combination; it's checked, registered and saved immediately. quick reads your macOS shortcut settings and rejects combinations macOS already owns, telling you which feature owns them (e.g. ⌘Space → Spotlight, ⌃Space → input source). On macOS such a registration would "succeed" but never fire. To use one anyway, turn it off in **System Settings → Keyboard → Keyboard Shortcuts**, then type it into the *…vagy írd be* field. Everyday shortcuts like ⌘C, ⌘V, ⌘Q and ⌘Tab are always refused. |
| Keychain prompt after every rebuild | Unsigned dev builds count as a new app after each rebuild, so macOS asks again whether quick may read its saved key. Choose *Always Allow*. If you deny it, the log shows `keychain error`. |
| "A quick szerver jelenleg nem érhető el" | `BACKEND_URL` isn't set or the Worker isn't deployed. Saving your own API key still works. |
| Clipboard image lost | quick restores text and images. Other formats (e.g. files copied in Finder) can't be restored. |
