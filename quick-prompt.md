# quick — Claude Code build specification

Build **"quick"**, a polished, cross-platform desktop AI helper app, plus a small secure backend. Use the name `quick` everywhere (window title, product name, package identifier, binary). This is a normal, visible user-space application — **no kernel code, no stealth, no screen-capture evasion, no hiding from other software.**

Scaffold the entire project end to end, implement every feature below, and finish with clear run + deploy instructions. Work in small, well-structured commits.

---

## 1. What the app does (core loop)
1. I select text in any app (browser, PDF, editor).
2. I press a global hotkey (default `Cmd+Shift+Space` on macOS, `Ctrl+Shift+Space` on Windows; configurable).
3. The app captures the selected text, sends it to the AI, and shows the streamed answer in a small overlay window in a bottom corner of the screen.

**Selection capture (do this carefully):** save the current clipboard contents, programmatically send a copy keystroke (`Cmd+C` / `Ctrl+C`) to the focused app, wait ~120ms, read the clipboard, then **restore the original clipboard** so I never lose what was there. If the clipboard is unchanged/empty after the copy, show a gentle "Nincs kijelölt szöveg" message in the overlay instead of calling the AI.

---

## 2. Tech stack
- **Tauri v2** — Rust backend + TypeScript frontend. Clean, modern, minimal styling (no heavy UI framework needed; a small one like Svelte or plain TS is fine).
- Plugins: `tauri-plugin-global-shortcut`, `tauri-plugin-clipboard-manager`, `tauri-plugin-autostart`, `tauri-plugin-store` (for non-secret settings).
- **Secrets in the OS keychain** via the `keyring` crate (macOS Keychain / Windows Credential Manager). API keys must NEVER be written to disk in plaintext, to the store, or to logs.
- For simulating the copy keystroke cross-platform use a crate such as `enigo` (or platform APIs).
- Primary dev/test target: **macOS (Apple Silicon)**. Must also build and run on Windows 10/11.

---

## 3. AI providers
- **Default provider: Anthropic native Messages API.**
  - Endpoint `https://api.anthropic.com/v1/messages`.
  - Headers: `x-api-key: <key>`, `anthropic-version: 2023-06-01`, `content-type: application/json`.
  - Use the Messages request format and **stream the response** via SSE (`"stream": true`), rendering tokens as they arrive.
  - Default model: a current Claude model (editable in settings).
- **Also support an OpenAI-compatible provider** (configurable base URL + `/chat/completions`, `Authorization: Bearer <key>`, SSE streaming) as a selectable alternative.
- Provider is chosen in settings; default to Anthropic.

---

## 4. Overlay window (make it feel premium)
- Separate Tauri window: frameless (`decorations: false`), `transparent: true`, `alwaysOnTop: true`, `skipTaskbar: true`, not focusable-stealing where avoidable.
- Rounded corners, subtle drop shadow, clean padding.
- Anchored bottom-right by default; a setting switches it to bottom-left. **Draggable**, and it **remembers its last position** across launches.
- Adjustable opacity (default ~90%). Smooth fade-in / fade-out animation.
- Compact: about 380px wide, max ~500px tall, with a scrollable answer area.
- **Markdown rendering** for the answer (code blocks with monospace, bold, lists, inline code).
- Loading spinner while waiting for the first token; then stream.
- Dismiss with `Esc` or a small × button. Optional auto-dismiss after N seconds (setting, default off).
- A small **"Copy answer"** button.
- A one-line status chip showing the active mode: **"Saját kulcs" / "Közös kulcs" / "Közös kulcs kikapcsolva"**.

---

## 5. Settings window
- API key field (stored in keychain). Separate fields per provider if helpful.
- Provider selector (Anthropic native / OpenAI-compatible).
- Model name; base URL (only for OpenAI-compatible mode).
- Custom system prompt (default: `"Answer concisely and clearly."`).
- Global hotkey (rebindable), corner (left/right), opacity slider, auto-dismiss toggle + seconds, launch-at-login toggle.
- **"Test connection"** button that does a tiny real request and reports success/failure.
- All non-secret settings persisted via `tauri-plugin-store`; secrets via keychain only.

---

## 6. Key resolution & shared-key flow
Resolve which credentials to use, in this order:
1. **If I have entered my own API key** → call the AI provider **directly** from the app with it. Fully independent of the backend (works even if the backend is down or the shared key is disabled).
2. **Otherwise** → call the backend `/chat` endpoint, which uses the shared key. If the backend replies `403 { "error": "shared_disabled" }`, show in the overlay: *"A közös hozzáférés ki van kapcsolva — adj meg saját API-kulcsot a beállításokban."*

The backend base URL is baked into the app config (a plain URL — not a secret).

---

## 7. Backend — secure proxy with a remote kill switch (`server/` folder)
Create a **Cloudflare Worker** named `quick-proxy`. **The shared API key must never ship inside the desktop app — it lives only on the Worker.**

- KV namespace `QUICK_KV`:
  - `master_api_key` — the shared Anthropic key (set/removed via admin endpoints; may be absent).
  - session tokens (short TTL) for admin auth.
- Worker secret `ADMIN_PASSWORD` (default value `gyoradminapp`; admin username is `admin`). Never stored in the client.

Endpoints:
- `POST /chat` — body `{ messages, model, system? }`. If `master_api_key` exists in KV, forward to **Anthropic's Messages API** using it and **stream** the response back to the client. If it is absent, return `403 { "error": "shared_disabled" }`.
- `POST /admin/login` — `{ username, password }`, verified against `admin` + `ADMIN_PASSWORD`. On success return a **short-lived session token** (e.g. 30 min, stored in KV).
- `PUT /admin/key` — requires a valid admin session token. Body `{ key }` → store it as `master_api_key`.
- `DELETE /admin/key` — requires admin token → delete `master_api_key` from KV. **This is the kill switch: shared access stops instantly for everyone, while users with their own key keep working.**
- `GET /admin/status` — requires admin token → `{ hasSharedKey: boolean }`.

Hardening:
- **Per-IP rate limiting** on `/chat` (KV-based counter with a short window) to limit abuse of the shared key.
- Reject oversized request bodies.
- Handle CORS for the app's origin.
- Never log the key or full message contents.
- Include `wrangler.toml` and a `server/README.md` with exact deploy steps.

---

## 8. Admin mode (in the app)
- An "Admin" tab with a login form (username + password) → `POST /admin/login`; store the returned session token in memory (not on disk).
- After login: a field to **set the shared key** (`PUT /admin/key`), a **"Közös kulcs törlése / kikapcsolása"** button (`DELETE /admin/key`), and a status line from `GET /admin/status`.
- The admin password is verified server-side only; do not hardcode or check it in the client.

---

## 9. macOS permissions
- Selection capture via simulated `Cmd+C` needs **Accessibility permission**. On first run (or when capture fails), detect this and show a clear message with a button/link to open *System Settings → Privacy & Security → Accessibility*, explaining why it's needed. Don't crash when permission is missing.

---

## 10. Robustness & edge cases
Handle gracefully, always with a friendly message in the overlay (never crash):
- No API key configured and shared key disabled.
- Empty/failed selection capture.
- Network failure / timeout.
- API error responses (401 bad key, 429 rate limit, 5xx) — show a short readable reason.
- Backend unreachable.
- Very long selections — truncate sensibly or warn.

---

## 11. Tray & lifecycle
- System-tray (menu bar on macOS) icon with: **Show settings**, **Quit**.
- Start minimized to the tray; the overlay only appears on the hotkey.
- Launch-at-login respects the setting via `tauri-plugin-autostart`.

---

## 12. CI — cross-platform release builds
- Add a **GitHub Actions** workflow using `tauri-apps/tauri-action` that builds and uploads installers for **macOS (`.dmg`)** and **Windows (`.msi`/`.exe`)** when I push a version tag matching `v*`. I develop on macOS and cannot cross-compile Windows locally, so this is how Windows builds are produced.
- Unsigned builds are fine. Document in the README that macOS Gatekeeper / Windows SmartScreen will warn on first launch and how to open anyway.
- Add a README section: how to trigger a release (`git tag v0.1.0 && git push origin v0.1.0`) and where the installers appear (repo → Releases).

---

## 13. Security requirements (summary)
- API keys only in the OS keychain; never in the repo, the store, logs, or the shipped binary.
- Shared key only on the Cloudflare Worker (KV); revocable live via the kill switch.
- Admin password only as a Worker secret, verified server-side.
- A proper `.gitignore` (ignore `node_modules`, `target`, build output, `.env*`, local secrets).

---

## 14. Deliverables / acceptance criteria
Before you're done, verify:
- [ ] `npm run tauri dev` runs the app on macOS; hotkey captures selection and streams an answer into the corner overlay (tested with my own Anthropic key).
- [ ] Settings persist; API key is stored in the keychain (confirm it's not in any plaintext file).
- [ ] Overlay is draggable, remembers position, adjustable opacity, markdown renders, copy button works.
- [ ] With no personal key set, the app uses the backend; when the shared key is deleted via admin, the app shows the "disabled" message; a personal key still works.
- [ ] Admin login + set/delete shared key work against the deployed Worker.
- [ ] `server/` deploys to Cloudflare with documented steps; `/chat` streams; kill switch works.
- [ ] GitHub Actions workflow builds macOS + Windows installers on a `v*` tag.
- [ ] Root `README.md` covers: prerequisites, run, build, backend deploy, admin usage, release process.

Now scaffold the project, implement everything, and print the run + deploy instructions at the end.
