// Hotkey recorder helpers: turn a KeyboardEvent into a Tauri accelerator
// string (e.g. "CommandOrControl+Space") and render it nicely. Final
// validation (incl. "is it taken by macOS?") happens in Rust.

const MODIFIER_CODES = new Set([
  "ShiftLeft", "ShiftRight", "ControlLeft", "ControlRight",
  "AltLeft", "AltRight", "MetaLeft", "MetaRight", "OSLeft", "OSRight",
]);

/** Every key the global-shortcut parser can register (KeyboardEvent.code names). */
const SUPPORTED = new Set([
  "Backquote", "Backslash", "BracketLeft", "BracketRight", "Comma", "Equal", "Minus", "Period",
  "Quote", "Semicolon", "Slash", "Backspace", "CapsLock", "Enter", "Space", "Tab", "Delete",
  "End", "Home", "Insert", "PageDown", "PageUp", "PrintScreen", "ScrollLock", "Pause",
  "ArrowDown", "ArrowLeft", "ArrowRight", "ArrowUp", "NumLock",
  "NumpadAdd", "NumpadDecimal", "NumpadDivide", "NumpadEnter", "NumpadEqual", "NumpadMultiply", "NumpadSubtract",
  "AudioVolumeDown", "AudioVolumeUp", "AudioVolumeMute", "MediaPlayPause", "MediaStop",
  "MediaTrackNext", "MediaTrackPrevious",
]);

function isSupported(code: string): boolean {
  return (
    /^Key[A-Z]$/.test(code) ||
    /^Digit[0-9]$/.test(code) ||
    /^Numpad[0-9]$/.test(code) ||
    /^F([1-9]|1[0-9]|2[0-4])$/.test(code) ||
    SUPPORTED.has(code)
  );
}

const isFunctionKey = (code: string) => /^F([1-9]|1[0-9]|2[0-4])$/.test(code);

export type RecordResult =
  | { kind: "pending" } // only modifiers held so far
  | { kind: "ok"; accelerator: string }
  | { kind: "error"; message: string };

/**
 * Any single modifier (⌘/Ctrl/⌥/Alt) + one key is accepted, e.g. ⌘Space or
 * ⌃Q. F1–F24 also work alone or with ⇧. Letters etc. need a real modifier,
 * otherwise the shortcut would hijack normal typing.
 */
export function recordFromEvent(e: KeyboardEvent, isMac: boolean): RecordResult {
  if (MODIFIER_CODES.has(e.code)) return { kind: "pending" };
  if (e.code === "Escape") return { kind: "error", message: "Az Esc a válaszablak bezárására van fenntartva." };
  if (!isSupported(e.code)) {
    return { kind: "error", message: `Ez a billentyű (${e.code || e.key}) nem használható globális gyorsbillentyűként. Válassz másikat.` };
  }

  const parts: string[] = [];
  // The "primary" modifier (⌘ on macOS, Ctrl elsewhere) is stored portably.
  if (isMac ? e.metaKey : e.ctrlKey) parts.push("CommandOrControl");
  if (isMac && e.ctrlKey) parts.push("Control");
  if (!isMac && e.metaKey) parts.push("Super");
  if (e.altKey) parts.push("Alt");
  if (e.shiftKey) parts.push("Shift");

  const hasStrongModifier = parts.some((p) => p !== "Shift");
  if (!hasStrongModifier && !isFunctionKey(e.code)) {
    return {
      kind: "error",
      message: isMac
        ? "Ehhez kell egy ⌘, ⌃ vagy ⌥ módosító is (az F1–F24 önmagában is jó)."
        : "Ehhez kell egy Ctrl vagy Alt módosító is (az F1–F24 önmagában is jó).",
    };
  }
  const key = e.code.replace(/^Key/, "").replace(/^Digit/, "");
  parts.push(key);
  return { kind: "ok", accelerator: parts.join("+") };
}

/**
 * Normalise typed input such as "cmd + space", "⌘⇧Space" or "ctrl-q" into an
 * accelerator string the Rust parser understands.
 */
export function normalizeTyped(input: string): string {
  return input
    .replace(/⌘/g, "Cmd+")
    .replace(/⌥/g, "Alt+")
    .replace(/⌃/g, "Ctrl+")
    .replace(/⇧/g, "Shift+")
    .replace(/\s*[+\-]\s*/g, "+")
    .replace(/\s+/g, "+")
    .replace(/\++/g, "+")
    .replace(/^\+|\+$/g, "")
    .replace(/\bopt(ion)?\b/gi, "Alt")
    .replace(/\bwin\b/gi, "Super");
}

/** Human-friendly rendering: "⌘ ⇧ Space" on macOS, "Ctrl + Shift + Space" elsewhere. */
export function displayAccelerator(acc: string, isMac: boolean): string {
  const mac: Record<string, string> = {
    commandorcontrol: "⌘", cmdorctrl: "⌘", command: "⌘", cmd: "⌘", super: "⌘", meta: "⌘",
    control: "⌃", ctrl: "⌃", alt: "⌥", option: "⌥", shift: "⇧",
  };
  const win: Record<string, string> = {
    commandorcontrol: "Ctrl", cmdorctrl: "Ctrl", control: "Ctrl", ctrl: "Ctrl",
    super: "Win", meta: "Win", command: "Win", cmd: "Win", alt: "Alt", option: "Alt", shift: "Shift",
  };
  const arrows: Record<string, string> = { ArrowUp: "↑", ArrowDown: "↓", ArrowLeft: "←", ArrowRight: "→" };
  const map = isMac ? mac : win;
  return acc
    .split("+")
    .map((p) => map[p.toLowerCase()] ?? arrows[p] ?? p)
    .join(isMac ? " " : " + ");
}
