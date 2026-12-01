// Compact overlay: just the streamed answer, a tiny copy button and ×.
//
// Events from Rust (src-tauri/src/overlay.rs, hotkey.rs):
//   overlay:config   { opacity, autoDismiss, autoDismissSecs }
//   overlay:start    { truncated }           new request (spinner)
//   overlay:delta    { text }                streamed answer text
//   overlay:done
//   overlay:error    { kind, message }
//   overlay:dismiss                          global Esc while visible
//
// The window never takes keyboard focus (so Esc arrives as a global
// shortcut), and it is resized to fit this page's content.

import "./overlay.css";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { api, type AppError, type OverlayConfig, type StartPayload } from "../shared/api";
import { renderMarkdown } from "./markdown";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

const card = $("card");
const scroll = $("scroll");
const loading = $("loading");
const answerEl = $("answer");
const errorBox = $("error");
const errorText = $("error-text");
const errorSettings = $<HTMLButtonElement>("error-settings");
const errorAccessibility = $<HTMLButtonElement>("error-accessibility");
const notice = $("notice");
const copyBtn = $<HTMLButtonElement>("copy");
const closeBtn = $<HTMLButtonElement>("close");

let config: OverlayConfig = { opacity: 0.9, autoDismiss: false, autoDismissSecs: 20 };
let answer = "";
let renderQueued = false;
let closing = false;

function applyConfig(c: OverlayConfig) {
  config = c;
  card.style.setProperty("--overlay-opacity", String(c.opacity));
}

// ---- Size to content ----------------------------------------------------------

let lastHeight = 0;
let sizeQueued = false;

/** Tell Rust how tall the window must be (card + 6px margin top/bottom). */
function syncSize() {
  if (sizeQueued) return;
  sizeQueued = true;
  requestAnimationFrame(() => {
    sizeQueued = false;
    const height = Math.ceil(card.offsetHeight + 12); // offsetHeight ignores the fade transform
    if (Math.abs(height - lastHeight) < 1) return;
    lastHeight = height;
    invoke("resize_overlay", { height }).catch(() => {});
  });
}
new ResizeObserver(syncSize).observe(card);

// ---- Rendering ----------------------------------------------------------------

/** Re-render markdown at most once per frame while tokens stream in. */
function queueRender() {
  if (renderQueued) return;
  renderQueued = true;
  requestAnimationFrame(() => {
    renderQueued = false;
    const nearBottom = scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight < 30;
    answerEl.innerHTML = renderMarkdown(answer);
    if (nearBottom) scroll.scrollTop = scroll.scrollHeight;
  });
}

function reset() {
  stopAutoDismiss();
  closing = false;
  answer = "";
  answerEl.innerHTML = "";
  answerEl.classList.add("streaming");
  errorBox.hidden = true;
  errorBox.classList.remove("soft");
  errorSettings.hidden = true;
  errorAccessibility.hidden = true;
  notice.hidden = true;
  loading.hidden = false;
  copyBtn.hidden = true;
  copyBtn.classList.remove("copied");
  scroll.scrollTop = 0;
}

function showCard() {
  card.classList.remove("shown");
  void card.offsetWidth; // restart the fade-in
  card.classList.add("shown");
  syncSize();
}

// ---- Close / auto-dismiss -------------------------------------------------------

async function close() {
  if (closing) return;
  closing = true;
  stopAutoDismiss();
  card.classList.remove("shown");
  await new Promise((r) => setTimeout(r, 150)); // let the fade-out finish
  await api.hideOverlay().catch(() => {});
}

let dismissTimer: number | undefined;
let dismissRemaining = 0;
let dismissStartedAt = 0;

function startAutoDismiss() {
  if (!config.autoDismiss) return;
  dismissRemaining = config.autoDismissSecs * 1000;
  resumeAutoDismiss();
}
function resumeAutoDismiss() {
  if (dismissRemaining <= 0 || dismissTimer !== undefined) return;
  dismissStartedAt = performance.now();
  dismissTimer = window.setTimeout(close, dismissRemaining);
}
function pauseAutoDismiss() {
  if (dismissTimer === undefined) return;
  clearTimeout(dismissTimer);
  dismissTimer = undefined;
  dismissRemaining -= performance.now() - dismissStartedAt;
}
function stopAutoDismiss() {
  if (dismissTimer !== undefined) clearTimeout(dismissTimer);
  dismissTimer = undefined;
  dismissRemaining = 0;
}

// Hovering pauses auto-dismiss so you can keep reading.
card.addEventListener("mouseenter", pauseAutoDismiss);
card.addEventListener("mouseleave", resumeAutoDismiss);

// ---- UI events --------------------------------------------------------------------

closeBtn.addEventListener("click", close);

copyBtn.addEventListener("click", async () => {
  if (!answer) return;
  try {
    await api.copyToClipboard(answer);
    copyBtn.classList.add("copied");
    setTimeout(() => copyBtn.classList.remove("copied"), 1200);
  } catch {
    /* ignore */
  }
});

errorAccessibility.addEventListener("click", () => {
  api.openAccessibilitySettings().catch(() => {});
  close();
});
errorSettings.addEventListener("click", () => {
  api.openSettings().catch(() => {});
  close();
});

// Links in answers must never navigate the overlay webview away.
answerEl.addEventListener("click", (e) => {
  if ((e.target as HTMLElement).closest("a")) e.preventDefault();
});

// ---- Backend events -----------------------------------------------------------------

const SOFT_ERRORS = new Set(["empty_selection", "rate_limited"]);
const SETTINGS_ERRORS = new Set(["shared_disabled", "auth", "backend_down", "provider", "internal"]);

async function init() {
  applyConfig(await api.getOverlayConfig().catch(() => config));

  await listen<OverlayConfig>("overlay:config", (e) => applyConfig(e.payload));

  await listen<StartPayload>("overlay:start", (e) => {
    reset();
    const t = e.payload.truncated;
    if (t) {
      const fmt = (n: number) => n.toLocaleString("hu-HU");
      notice.textContent = `Hosszú kijelölés: az első ${fmt(t.sentChars)} / ${fmt(t.originalChars)} karakter lett elküldve.`;
      notice.hidden = false;
    }
    showCard();
  });

  await listen<{ text: string }>("overlay:delta", (e) => {
    loading.hidden = true;
    answer += e.payload.text;
    copyBtn.hidden = false;
    queueRender();
  });

  await listen("overlay:done", () => {
    loading.hidden = true;
    answerEl.classList.remove("streaming");
    answerEl.innerHTML = renderMarkdown(answer);
    startAutoDismiss();
  });

  await listen<AppError>("overlay:error", (e) => {
    loading.hidden = true;
    answerEl.classList.remove("streaming");
    errorText.textContent = e.payload.message;
    errorBox.classList.toggle("soft", SOFT_ERRORS.has(e.payload.kind));
    errorSettings.hidden = !SETTINGS_ERRORS.has(e.payload.kind);
    errorAccessibility.hidden = e.payload.kind !== "accessibility";
    errorBox.hidden = false;
    showCard();
  });

  // Global Esc (registered by Rust only while the overlay is visible).
  await listen("overlay:dismiss", close);
}

init();
