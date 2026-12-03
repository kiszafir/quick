// Settings window: General / AI & key / Admin tabs.

import "./settings.css";
import { listen } from "@tauri-apps/api/event";
import { api, MODE_LABELS, toAppError, type Corner, type Mode, type Provider, type ProviderInfo, type Settings } from "../shared/api";
import { displayAccelerator, normalizeTyped, recordFromEvent } from "./hotkey";

const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;

// ---- Elements ---------------------------------------------------------------

const el = {
  hotkey: $<HTMLButtonElement>("hotkey"),
  corner: $("corner"),
  opacity: $<HTMLInputElement>("opacity"),
  opacityValue: $("opacity-value"),
  resetPos: $<HTMLButtonElement>("reset-pos"),
  autoDismiss: $<HTMLInputElement>("auto-dismiss"),
  autoDismissSecs: $<HTMLInputElement>("auto-dismiss-secs"),
  launchAtLogin: $<HTMLInputElement>("launch-at-login"),

  provider: $("provider"),
  providerHelp: $("provider-help"),
  apiKeyLabel: $("api-key-label"),
  apiKey: $<HTMLInputElement>("api-key"),
  saveKey: $<HTMLButtonElement>("save-key"),
  clearKey: $<HTMLButtonElement>("clear-key"),
  keyState: $("key-state"),
  baseUrl: $<HTMLInputElement>("base-url"),
  baseUrlRow: $("base-url-row"),
  axBanner: $("ax-banner"),
  axOpen: $<HTMLButtonElement>("ax-open"),
  axRecheck: $<HTMLButtonElement>("ax-recheck"),
  model: $<HTMLInputElement>("model"),
  systemPrompt: $<HTMLTextAreaElement>("system-prompt"),
  test: $<HTMLButtonElement>("test"),
  testResult: $("test-result"),

  modeBadge: $("mode-badge"),
  modeHint: $("mode-hint"),

  savebar: $("savebar"),
  save: $<HTMLButtonElement>("save"),
  saveMsg: $("save-msg"),

  loginForm: $<HTMLFormElement>("login-form"),
  adminUser: $<HTMLInputElement>("admin-user"),
  adminPass: $<HTMLInputElement>("admin-pass"),
  login: $<HTMLButtonElement>("login"),
  loginResult: $("login-result"),
  adminPanel: $("admin-panel"),
  adminStatus: $("admin-status"),
  adminRefresh: $<HTMLButtonElement>("admin-refresh"),
  sharedKey: $<HTMLInputElement>("shared-key"),
  setShared: $<HTMLButtonElement>("set-shared"),
  deleteShared: $<HTMLButtonElement>("delete-shared"),
  deleteConfirm: $("delete-confirm"),
  deleteYes: $<HTMLButtonElement>("delete-yes"),
  deleteNo: $<HTMLButtonElement>("delete-no"),
  adminResult: $("admin-result"),
  logout: $<HTMLButtonElement>("logout"),
};

let isMac = navigator.userAgent.includes("Mac");
let current: Settings; // last saved settings
let draft: Settings; // what the form currently shows
let providers: ProviderInfo[] = [];

const PROVIDER_TEXT: Record<Provider, { help: string; keyLabel: string; placeholder: string }> = {
  "openai-compatible": {
    help: "Bármely OpenAI-kompatibilis API (Gemini, OpenAI, …) — Bearer kulccsal.",
    keyLabel: "Saját API-kulcs (OpenAI-kompatibilis, pl. Gemini)",
    placeholder: "AIza… / sk-…",
  },
  anthropic: {
    help: "Az Anthropic natív Messages API-ja (Claude modellek).",
    keyLabel: "Saját Anthropic API-kulcs",
    placeholder: "sk-ant-…",
  },
};

const providerInfo = (p: Provider) => providers.find((x) => x.id === p)!;
const hasKey = () => providerInfo(draft.provider)?.hasApiKey ?? false;


// ---- Helpers ------------------------------------------------------------------

function setResult(node: HTMLElement, text: string, kind: "ok" | "err" | "" = "") {
  node.textContent = text;
  node.className = `result ${kind}`.trim();
}

/** Disable a button while an async action runs. */
async function busy<T>(btn: HTMLButtonElement, fn: () => Promise<T>): Promise<T | undefined> {
  btn.disabled = true;
  try {
    return await fn();
  } finally {
    btn.disabled = false;
  }
}

function isDirty(): boolean {
  const strip = (s: Settings) => JSON.stringify({ ...s, overlayPosition: null });
  return strip(current) !== strip(draft);
}

function refreshDirty() {
  el.save.classList.toggle("dirty", isDirty());
}

// ---- Tabs -----------------------------------------------------------------------

document.querySelectorAll<HTMLButtonElement>(".tab").forEach((tab) => {
  tab.addEventListener("click", () => {
    const name = tab.dataset.tab!;
    document.querySelectorAll(".tab").forEach((t) => t.classList.toggle("active", t === tab));
    document.querySelectorAll<HTMLElement>(".panel").forEach((p) =>
      p.classList.toggle("active", p.dataset.panel === name),
    );
    el.savebar.hidden = name === "admin";
    if (name === "admin") refreshAdmin();
  });
});

// ---- Form <-> draft ---------------------------------------------------------------

function render() {
  el.hotkey.textContent = displayAccelerator(draft.hotkey, isMac);
  el.corner.querySelectorAll<HTMLButtonElement>("button").forEach((b) =>
    b.classList.toggle("active", b.dataset.value === draft.corner),
  );
  el.opacity.value = String(Math.round(draft.opacity * 100));
  el.opacityValue.textContent = `${Math.round(draft.opacity * 100)}%`;
  el.autoDismiss.checked = draft.autoDismiss;
  el.autoDismissSecs.value = String(draft.autoDismissSecs);
  el.autoDismissSecs.disabled = !draft.autoDismiss;
  el.launchAtLogin.checked = draft.launchAtLogin;
  el.provider.querySelectorAll<HTMLButtonElement>("button").forEach((b) =>
    b.classList.toggle("active", b.dataset.value === draft.provider),
  );
  const text = PROVIDER_TEXT[draft.provider];
  el.providerHelp.textContent = text.help;
  el.apiKeyLabel.textContent = text.keyLabel;
  // Base URL only applies to the OpenAI-compatible provider; Anthropic
  // always uses its own API host.
  el.baseUrlRow.hidden = draft.provider === "anthropic";
  el.baseUrl.placeholder = providerInfo("openai-compatible").defaultBaseUrl;
  el.model.placeholder = providerInfo(draft.provider).defaultModel;
  el.baseUrl.value = draft.baseUrl;
  el.model.value = draft.model;
  el.systemPrompt.value = draft.systemPrompt;
  el.keyState.textContent = hasKey()
    ? "✓ Kulcs elmentve a rendszer kulcstartójában. Új kulcs megadásával felülírhatod."
    : "Nincs saját kulcs — a quick a közös kulcsot használja.";
  el.apiKey.placeholder = hasKey() ? "•••••••••••••••• (elmentve)" : text.placeholder;
  refreshDirty();
}

el.corner.addEventListener("click", (e) => {
  const btn = (e.target as HTMLElement).closest("button");
  if (!btn) return;
  draft.corner = btn.dataset.value as Corner;
  render();
});
// Switching provider swaps the model to that provider's default, unless
// the user had typed a custom one. The (OpenAI-compatible) base URL is kept.
el.provider.addEventListener("click", (e) => {
  const btn = (e.target as HTMLElement).closest("button");
  if (!btn || btn.dataset.value === draft.provider) return;
  const prev = providerInfo(draft.provider);
  const next = providerInfo(btn.dataset.value as Provider);
  if (!draft.model.trim() || draft.model.trim() === prev.defaultModel) draft.model = next.defaultModel;
  draft.provider = next.id;
  el.apiKey.value = "";
  render();
});

el.opacity.addEventListener("input", () => {
  draft.opacity = Number(el.opacity.value) / 100;
  render();
});
el.autoDismiss.addEventListener("change", () => {
  draft.autoDismiss = el.autoDismiss.checked;
  render();
});
el.autoDismissSecs.addEventListener("input", () => {
  draft.autoDismissSecs = Math.max(3, Math.min(600, Number(el.autoDismissSecs.value) || 20));
  refreshDirty();
});
el.launchAtLogin.addEventListener("change", () => {
  draft.launchAtLogin = el.launchAtLogin.checked;
  refreshDirty();
});
el.baseUrl.addEventListener("input", () => {
  draft.baseUrl = el.baseUrl.value;
  refreshDirty();
});
el.model.addEventListener("input", () => {
  draft.model = el.model.value;
  refreshDirty();
});
el.systemPrompt.addEventListener("input", () => {
  draft.systemPrompt = el.systemPrompt.value;
  refreshDirty();
});

// ---- Hotkey recorder --------------------------------------------------------------
//
// WebKit doesn't give a clicked <button> keyboard focus, so keys are read
// at the window level while recording. The current global hotkey is
// suspended meanwhile, otherwise the OS would swallow that combination
// (and run a capture) before the page ever saw it.

let recording = false;
const hotkeyMsg = $("hotkey-msg");

function startRecording() {
  if (recording) return;
  recording = true;
  el.hotkey.classList.add("recording");
  el.hotkey.textContent = "Nyomd le a kombinációt…";
  setResult(hotkeyMsg, "");
  api.hotkeyRecording(true).catch(() => {});
  window.addEventListener("keydown", onRecordKey, true);
}

function stopRecording() {
  if (!recording) return;
  recording = false;
  el.hotkey.classList.remove("recording");
  window.removeEventListener("keydown", onRecordKey, true);
  api.hotkeyRecording(false).catch(() => {});
  render();
}

async function onRecordKey(e: KeyboardEvent) {
  e.preventDefault();
  e.stopPropagation();
  if (e.key === "Escape" && !e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey) {
    stopRecording();
    return;
  }
  const r = recordFromEvent(e, isMac);
  if (r.kind === "pending") {
    // Only modifiers so far: show them live.
    const mods = [e.ctrlKey && (isMac ? "⌃" : "Ctrl"), e.altKey && (isMac ? "⌥" : "Alt"), e.shiftKey && (isMac ? "⇧" : "Shift"), e.metaKey && (isMac ? "⌘" : "Win")].filter(Boolean);
    el.hotkey.textContent = mods.length ? `${mods.join(isMac ? " " : " + ")} …` : "Nyomd le a kombinációt…";
    return;
  }
  if (r.kind === "error") {
    // Keep recording so another combination can be tried right away.
    setResult(hotkeyMsg, r.message, "err");
    el.hotkey.textContent = "Nyomd le a kombinációt…";
    return;
  }
  window.removeEventListener("keydown", onRecordKey, true);
  el.hotkey.textContent = displayAccelerator(r.accelerator, isMac);
  await applyHotkey(r.accelerator);
  stopRecording();
}

/** Validate (incl. system conflicts), register and save in Rust. The old
 *  hotkey stays active if this fails. */
async function applyHotkey(accelerator: string): Promise<boolean> {
  setResult(hotkeyMsg, "Ellenőrzés…");
  try {
    const saved = await api.setHotkey(accelerator);
    current.hotkey = saved;
    draft.hotkey = saved;
    setResult(hotkeyMsg, `Mentve — az új gyorsbillentyű aktív: ${displayAccelerator(saved, isMac)}`, "ok");
    render();
    return true;
  } catch (err) {
    setResult(hotkeyMsg, toAppError(err).message, "err");
    return false;
  }
}

// Typed fallback for combinations macOS intercepts before quick sees them
// (e.g. ⌘Space while Spotlight still owns it).
const hotkeyText = $<HTMLInputElement>("hotkey-text");
const hotkeyApply = $<HTMLButtonElement>("hotkey-apply");
async function applyTyped() {
  const typed = normalizeTyped(hotkeyText.value);
  if (!typed) return;
  if (await applyHotkey(typed)) hotkeyText.value = "";
}
hotkeyApply.addEventListener("click", () => busy(hotkeyApply, applyTyped));
hotkeyText.addEventListener("keydown", (e) => {
  if (e.key === "Enter") {
    e.preventDefault();
    busy(hotkeyApply, applyTyped);
  }
});

el.hotkey.addEventListener("click", () => (recording ? stopRecording() : startRecording()));
// Leaving the window (or clicking elsewhere) cancels recording.
window.addEventListener("blur", stopRecording);
document.addEventListener("mousedown", (e) => {
  if (recording && e.target !== el.hotkey) stopRecording();
});

// ---- Save -----------------------------------------------------------------------------

el.save.addEventListener("click", () =>
  busy(el.save, async () => {
    try {
      current = await api.saveSettings(draft);
      draft = structuredClone(current);
      render();
      setResult(el.saveMsg, "Mentve ✓", "ok");
      setTimeout(() => setResult(el.saveMsg, ""), 2000);
    } catch (e) {
      setResult(el.saveMsg, toAppError(e).message, "err");
    }
  }),
);

el.resetPos.addEventListener("click", () =>
  busy(el.resetPos, async () => {
    await api.resetOverlayPosition().catch(() => {});
    setResult(el.saveMsg, "Az ablak a következő megnyitáskor a sarokban jelenik meg.", "ok");
  }),
);

// ---- API key ----------------------------------------------------------------------------

el.saveKey.addEventListener("click", () =>
  busy(el.saveKey, async () => {
    try {
      await api.setApiKey(draft.provider, el.apiKey.value);
      el.apiKey.value = "";
      providerInfo(draft.provider).hasApiKey = true;
      render();
      setResult(el.testResult, "Kulcs elmentve.", "ok");
      refreshMode();
    } catch (e) {
      setResult(el.testResult, toAppError(e).message, "err");
    }
  }),
);

el.clearKey.addEventListener("click", () =>
  busy(el.clearKey, async () => {
    try {
      await api.clearApiKey(draft.provider);
      providerInfo(draft.provider).hasApiKey = false;
      el.apiKey.value = "";
      render();
      setResult(el.testResult, "Saját kulcs törölve.", "ok");
      refreshMode();
    } catch (e) {
      setResult(el.testResult, toAppError(e).message, "err");
    }
  }),
);

el.test.addEventListener("click", () =>
  busy(el.test, async () => {
    // Test what is saved — save pending AI settings first.
    if (isDirty()) {
      try {
        current = await api.saveSettings(draft);
        draft = structuredClone(current);
        render();
      } catch (e) {
        setResult(el.testResult, toAppError(e).message, "err");
        return;
      }
    }
    setResult(el.testResult, "Tesztelés… (valódi kérés a modellnek)");
    try {
      const r = await api.testConnection();
      el.testResult.className = `result ${r.ok ? "ok" : "err"}`;
      el.testResult.replaceChildren();
      const head = document.createElement("div");
      head.textContent = r.ok ? `✓ Működik (${r.millis} ms) — válasz: „${r.message}”` : `✗ ${r.message}`;
      const detail = document.createElement("div");
      detail.className = "detail";
      detail.textContent = [r.url && `POST ${r.url}`, `modell: ${r.model}`, r.mode === "own" ? "saját kulcs" : "közös kulcs"]
        .filter(Boolean)
        .join(" · ");
      el.testResult.append(head, detail);
    } catch (e) {
      setResult(el.testResult, toAppError(e).message, "err");
    }
    refreshMode();
  }),
);

// ---- Mode badge -------------------------------------------------------------------------

const MODE_HINTS: Record<Mode, string> = {
  own: "A kéréseid közvetlenül a szolgáltatóhoz mennek.",
  shared: "A quick szerver közös kulcsát használod.",
  shared_disabled: "Adj meg saját API-kulcsot az „AI és kulcs” fülön.",
  unknown: "A quick szerver nem érhető el. Saját kulccsal továbbra is működik.",
};

async function refreshMode() {
  const mode = await api.getMode().catch(() => "unknown" as Mode);
  el.modeBadge.textContent = MODE_LABELS[mode];
  el.modeBadge.className = `badge ${mode}`;
  el.modeHint.textContent = MODE_HINTS[mode];
}

// ---- Admin --------------------------------------------------------------------------------

function showAdminStatus(hasSharedKey: boolean) {
  el.adminStatus.textContent = hasSharedKey ? "● Közös kulcs beállítva (aktív)" : "○ Nincs közös kulcs (kikapcsolva)";
  el.adminStatus.className = `status-line ${hasSharedKey ? "on" : "off"}`;
}

function setAdminLoggedIn(loggedIn: boolean) {
  if (!loggedIn) showDeleteConfirm(false);
  el.loginForm.hidden = loggedIn;
  el.adminPanel.hidden = !loggedIn;
}

async function handleAdminError(e: unknown) {
  const err = toAppError(e);
  if (err.kind === "admin_auth") {
    setAdminLoggedIn(false);
    setResult(el.loginResult, err.message, "err");
  } else {
    setResult(el.adminResult, err.message, "err");
  }
}

async function refreshAdmin() {
  const loggedIn = await api.adminIsLoggedIn().catch(() => false);
  setAdminLoggedIn(loggedIn);
  if (!loggedIn) return;
  try {
    showAdminStatus((await api.adminStatus()).hasSharedKey);
  } catch (e) {
    handleAdminError(e);
  }
}

el.loginForm.addEventListener("submit", (e) => {
  e.preventDefault();
  busy(el.login, async () => {
    setResult(el.loginResult, "Bejelentkezés…");
    try {
      const status = await api.adminLogin(el.adminUser.value, el.adminPass.value);
      el.adminPass.value = "";
      setResult(el.loginResult, "");
      setAdminLoggedIn(true);
      showAdminStatus(status.hasSharedKey);
      setResult(el.adminResult, "");
    } catch (err) {
      setResult(el.loginResult, toAppError(err).message, "err");
    }
  });
});

el.adminRefresh.addEventListener("click", () => busy(el.adminRefresh, refreshAdmin));

el.setShared.addEventListener("click", () =>
  busy(el.setShared, async () => {
    try {
      const status = await api.adminSetKey(el.sharedKey.value);
      el.sharedKey.value = "";
      showAdminStatus(status.hasSharedKey);
      setResult(el.adminResult, "Közös kulcs elmentve a szerveren.", "ok");
      refreshMode();
    } catch (e) {
      handleAdminError(e);
    }
  }),
);

// Kill switch with an in-page confirmation. (window.confirm() can't be
// used: Tauri's WKWebView doesn't implement it and silently returns false,
// which made this button do nothing.)
function showDeleteConfirm(show: boolean) {
  el.deleteConfirm.hidden = !show;
  el.deleteShared.disabled = show;
}

el.deleteShared.addEventListener("click", () => {
  setResult(el.adminResult, "");
  showDeleteConfirm(true);
  el.deleteNo.focus();
});

el.deleteNo.addEventListener("click", () => showDeleteConfirm(false));

el.deleteYes.addEventListener("click", () =>
  busy(el.deleteYes, async () => {
    setResult(el.adminResult, "Törlés…");
    try {
      const status = await api.adminDeleteKey();
      showAdminStatus(status.hasSharedKey);
      setResult(el.adminResult, "Közös kulcs törölve — a közös hozzáférés kikapcsolva.", "ok");
      refreshMode();
    } catch (e) {
      handleAdminError(e);
    } finally {
      showDeleteConfirm(false);
    }
  }),
);

el.logout.addEventListener("click", async () => {
  await api.adminLogout();
  setAdminLoggedIn(false);
  setResult(el.adminResult, "");
});

// ---- Accessibility permission (macOS) ------------------------------------------

async function refreshAccessibility() {
  const granted = await api.accessibilityStatus().catch(() => true);
  el.axBanner.hidden = granted;
}

el.axOpen.addEventListener("click", () =>
  busy(el.axOpen, async () => {
    await api.openAccessibilitySettings().catch((e) => setResult(el.saveMsg, toAppError(e).message, "err"));
  }),
);
el.axRecheck.addEventListener("click", () => busy(el.axRecheck, refreshAccessibility));

// ---- Init -------------------------------------------------------------------------------------

async function init() {
  const view = await api.getSettings();
  isMac = view.platform === "macos";
  providers = view.providers;
  current = view.settings;
  draft = structuredClone(current);
  render();
  refreshMode();
  refreshAccessibility();
  await listen("mode:changed", refreshMode);
  // Refresh the badge and permission state whenever the window comes back
  // (e.g. after granting access in System Settings).
  window.addEventListener("focus", () => {
    refreshMode();
    refreshAccessibility();
  });
}

init().catch((e) => setResult(el.saveMsg, toAppError(e).message, "err"));
