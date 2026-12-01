// Typed wrappers around the Rust commands (see src-tauri/src/commands.rs).
// The webviews never see the API key or the admin token — only booleans.

import { invoke } from "@tauri-apps/api/core";

export type Corner = "bottom-right" | "bottom-left";
export type Provider = "openai-compatible" | "anthropic";

export interface Settings {
  hotkey: string;
  corner: Corner;
  opacity: number;
  autoDismiss: boolean;
  autoDismissSecs: number;
  launchAtLogin: boolean;
  provider: Provider;
  model: string;
  baseUrl: string;
  systemPrompt: string;
  overlayPosition: { x: number; y: number } | null;
}

export interface ProviderInfo {
  id: Provider;
  defaultBaseUrl: string;
  defaultModel: string;
  hasApiKey: boolean;
}

export interface SettingsView {
  settings: Settings;
  providers: ProviderInfo[];
  backendUrl: string;
  platform: "macos" | "windows" | "linux" | string;
}

export type Mode = "own" | "shared" | "shared_disabled" | "unknown";

export interface OverlayConfig {
  opacity: number;
  autoDismiss: boolean;
  autoDismissSecs: number;
}

export interface AdminStatus {
  sharedKeySet: boolean;
}

export type ErrorKind =
  | "empty_selection"
  | "accessibility"
  | "network"
  | "rate_limited"
  | "auth"
  | "shared_disabled"
  | "backend_down"
  | "provider"
  | "admin_auth"
  | "invalid_input"
  | "internal";

export interface AppError {
  kind: ErrorKind;
  message: string;
}

/** Normalise anything thrown by `invoke` into an AppError. */
export function toAppError(e: unknown): AppError {
  if (e && typeof e === "object" && "message" in e) {
    const o = e as Partial<AppError>;
    return { kind: (o.kind as ErrorKind) ?? "internal", message: String(o.message) };
  }
  return { kind: "internal", message: String(e) };
}

export const api = {
  getSettings: () => invoke<SettingsView>("get_settings"),
  saveSettings: (settings: Settings) => invoke<Settings>("save_settings", { settings }),
  resetOverlayPosition: () => invoke<void>("reset_overlay_position"),
  setApiKey: (provider: Provider, key: string) => invoke<void>("set_api_key", { provider, key }),
  clearApiKey: (provider: Provider) => invoke<void>("clear_api_key", { provider }),
  getMode: () => invoke<Mode>("get_mode"),
  testConnection: () => invoke<string>("test_connection"),

  hideOverlay: () => invoke<void>("hide_overlay"),
  getOverlayConfig: () => invoke<OverlayConfig>("get_overlay_config"),
  copyToClipboard: (text: string) => invoke<void>("copy_to_clipboard", { text }),
  openSettings: () => invoke<void>("open_settings"),

  adminLogin: (username: string, password: string) =>
    invoke<AdminStatus>("admin_login", { username, password }),
  adminLogout: () => invoke<void>("admin_logout"),
  adminIsLoggedIn: () => invoke<boolean>("admin_is_logged_in"),
  adminStatus: () => invoke<AdminStatus>("admin_status"),
  adminSetKey: (key: string) => invoke<AdminStatus>("admin_set_key", { key }),
  adminDeleteKey: () => invoke<AdminStatus>("admin_delete_key"),
};

export const MODE_LABELS: Record<Mode, string> = {
  own: "Saját kulcs",
  shared: "Közös kulcs",
  shared_disabled: "Közös kulcs kikapcsolva",
  unknown: "Szerver nem elérhető",
};
