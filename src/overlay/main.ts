// Overlay page: receives streamed answer events from Rust and renders them.
//
// Events (see src-tauri/src/overlay.rs):
//   overlay:config  { opacity, autoDismiss, autoDismissSecs }
//   overlay:start   { question: string | null, mode: "own" | "shared" }
//   overlay:delta   { text }
//   overlay:done
//   overlay:error   { kind, message }

import "./overlay.css";
import { listen } from "@tauri-apps/api/event";
import { api, type AppError, type OverlayConfig } from "../shared/api";
import { renderMarkdown } from "./markdown";

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;

const card = $("card");
const modePill = $("mode");
const question = $("question");
const scroll = $("scroll");
const loading = $("loading");
const loadingText = $("loading-text");
const answerEl = $("answer");
const errorBox = $("error");
const errorText = $("error-text");
const errorSettings = $<HTMLButtonElement>("error-settings");
const status = $("status");
const copyBtn = $<HTMLButtonElement>("copy");
const closeBtn = $<HTMLButtonElement>("close");
const dismissBar = $("dismiss-bar");

let config: OverlayConfig = { opacity: 0.9, autoDismiss: false, autoDismissSecs: 20 };
let answer = "";
let renderQueued = false;
let closing = false;

// ---- Config ---------------------------------------------------------------

function applyConfig(c: OverlayConfig) {
  config = c;
  card.style.setProperty("--overlay-opacity", String(c.opacity));
}

// ---- Rendering ------------------------------------------------------------

/** Re-render markdown at most once per frame while tokens stream in. */
function queueRender() {
  if (renderQueued) return;
  renderQueued = true;
  requestAnimationFrame(() => {
    renderQueued = false;
    const nearBottom = scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight < 40;
    answerEl.innerHTML = renderMarkdown(answer);
    if (nearBottom) scroll.scrollTop = scroll.scrollHeight;
  });
}

function reset() {
  stopAutoDismiss();
  closing = false;
  answer = "";
  answerEl.innerHTML = "";
  answerEl.classList.remove("streaming");
  errorBox.hidden = true;
  errorBox.classList.remove("soft");
  errorSettings.hidden = true;
  loading.hidden = false;
  loadingText.textContent = "Kijelölés beolvasása…";
  question.hidden = true;
  copyBtn.disabled = true;
  status.textContent = "";
  scroll.scrollTop = 0;
}

function showCard() {
  // Force a reflow so the fade-in transition runs every time.
  card.classList.remove("shown");
  void card.offsetWidth;
  card.classList.add("shown");
}

// ---- Close / auto-dismiss ---------------------------------------------------

async function close() {
  if (closing) return;
  closing = true;
  stopAutoDismiss();
  card.classList.remove("shown");
  await new Promise((r) => setTimeout(r, 170)); // let the fade-out finish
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
  const total = config.autoDismissSecs * 1000;
  dismissBar.style.transition = "none";
  dismissBar.style.transform = `scaleX(${dismissRemaining / total})`;
  void dismissBar.offsetWidth;
  dismissBar.style.transition = `transform ${dismissRemaining}ms linear`;
  dismissBar.style.transform = "scaleX(0)";
  dismissTimer = window.setTimeout(close, dismissRemaining);
}

function pauseAutoDismiss() {
  if (dismissTimer === undefined) return;
  clearTimeout(dismissTimer);
  dismissTimer = undefined;
  dismissRemaining -= performance.now() - dismissStartedAt;
  const total = config.autoDismissSecs * 1000;
  dismissBar.style.transition = "none";
  dismissBar.style.transform = `scaleX(${Math.max(0, dismissRemaining) / total})`;
}

function stopAutoDismiss() {
  if (dismissTimer !== undefined) clearTimeout(dismissTimer);
  dismissTimer = undefined;
  dismissRemaining = 0;
  dismissBar.style.transition = "none";
  dismissBar.style.transform = "scaleX(0)";
}

// Hovering the overlay pauses auto-dismiss so you can keep reading.
card.addEventListener("mouseenter", pauseAutoDismiss);
card.addEventListener("mouseleave", resumeAutoDismiss);

// ---- UI events --------------------------------------------------------------

closeBtn.addEventListener("click", close);
window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") {
    e.preventDefault();
    close();
  }
});

copyBtn.addEventListener("click", async () => {
  if (!answer) return;
  try {
    await api.copyToClipboard(answer);
    copyBtn.classList.add("copied");
    status.textContent = "Kimásolva a vágólapra ✓";
    setTimeout(() => copyBtn.classList.remove("copied"), 1200);
  } catch {
    status.textContent = "Másolás sikertelen";
  }
});

errorSettings.addEventListener("click", () => {
  api.openSettings();
  close();
});

// Links in answers must never navigate the overlay webview away.
answerEl.addEventListener("click", (e) => {
  if ((e.target as HTMLElement).closest("a")) e.preventDefault();
});

// ---- Backend events ---------------------------------------------------------

const SOFT_ERRORS = new Set(["empty_selection", "rate_limited"]);
const SETTINGS_ERRORS = new Set(["shared_disabled", "auth", "backend_down", "provider", "accessibility"]);

async function init() {
  applyConfig(await api.getOverlayConfig().catch(() => config));

  await listen<OverlayConfig>("overlay:config", (e) => applyConfig(e.payload));

  await listen<{ question: string | null; mode: "own" | "shared" }>("overlay:start", (e) => {
    reset();
    modePill.textContent = e.payload.mode === "own" ? "Saját kulcs" : "Közös kulcs";
    if (e.payload.question) {
      question.textContent = e.payload.question;
      question.hidden = false;
      loadingText.textContent = "Gondolkodom…";
      answerEl.classList.add("streaming");
      status.textContent = "Válasz generálása…";
    }
    showCard();
  });

  await listen<{ text: string }>("overlay:delta", (e) => {
    loading.hidden = true;
    answer += e.payload.text;
    copyBtn.disabled = false;
    queueRender();
  });

  await listen("overlay:done", () => {
    loading.hidden = true;
    answerEl.classList.remove("streaming");
    answerEl.innerHTML = renderMarkdown(answer);
    status.textContent = "Kész";
    startAutoDismiss();
  });

  await listen<AppError>("overlay:error", (e) => {
    loading.hidden = true;
    answerEl.classList.remove("streaming");
    errorText.textContent = e.payload.message;
    errorBox.classList.toggle("soft", SOFT_ERRORS.has(e.payload.kind));
    errorSettings.hidden = !SETTINGS_ERRORS.has(e.payload.kind);
    errorBox.hidden = false;
    status.textContent = answer ? "Megszakadt" : "";
    showCard();
  });
}

init();
