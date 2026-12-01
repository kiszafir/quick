// Hotkey recorder helpers: turn a KeyboardEvent into a Tauri accelerator
// string (e.g. "CommandOrControl+Shift+Space") and render it nicely.

const MODIFIER_CODES = new Set([
  "ShiftLeft", "ShiftRight", "ControlLeft", "ControlRight",
  "AltLeft", "AltRight", "MetaLeft", "MetaRight", "OSLeft", "OSRight",
]);

/** Map `KeyboardEvent.code` to the key name the global-shortcut parser accepts. */
function keyName(code: string): string | null {
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit[0-9]$/.test(code)) return code.slice(5);
  if (/^F([1-9]|1[0-9]|2[0-4])$/.test(code)) return code;
  const allowed = [
    "Space", "Enter", "Tab", "Backspace", "Delete", "Insert", "Home", "End",
    "PageUp", "PageDown", "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight",
    "Minus", "Equal", "BracketLeft", "BracketRight", "Backslash", "Semicolon",
    "Quote", "Backquote", "Comma", "Period", "Slash",
  ];
  return allowed.includes(code) ? code : null;
}

/**
 * Returns the accelerator for a keydown event, `null` while only modifiers
 * are held, or `"invalid"` if no Cmd/Ctrl/Alt modifier is involved (a
 * global shortcut without one would hijack normal typing).
 */
export function acceleratorFromEvent(e: KeyboardEvent, isMac: boolean): string | null | "invalid" {
  if (MODIFIER_CODES.has(e.code)) return null;
  const key = keyName(e.code);
  if (!key) return "invalid";

  const parts: string[] = [];
  // The "primary" modifier (Cmd on macOS, Ctrl elsewhere) is stored
  // portably as CommandOrControl.
  if (isMac ? e.metaKey : e.ctrlKey) parts.push("CommandOrControl");
  if (isMac && e.ctrlKey) parts.push("Control");
  if (!isMac && e.metaKey) parts.push("Super");
  if (e.altKey) parts.push("Alt");
  if (e.shiftKey) parts.push("Shift");

  const hasRealModifier = parts.some((p) => p !== "Shift");
  if (!hasRealModifier) return "invalid";
  parts.push(key);
  return parts.join("+");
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
