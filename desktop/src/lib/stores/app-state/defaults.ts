import { invoke } from "@tauri-apps/api/core";
import type { AppTab, DesktopSettings, WorkspaceInfo } from "$lib/types";
import { normalizeTheme } from "$lib/utils/theme";
import { VIEW_ORDER } from "$lib/shortcuts";

export interface DeleteTarget {
  title?: string;
  confirmLabel?: string;
  warning?: string;
  label: string;
  subtitle: string;
  onConfirm: () => Promise<void>;
}

const DEFAULT_TERMINAL_FONT_FAMILY =
  "JetBrains Mono, Fira Code, Cascadia Code, Ubuntu Mono, DejaVu Sans Mono, Liberation Mono, Consolas, monospace";

export function createDefaultWorkspaceInfo(): WorkspaceInfo {
  return {
    active_env: "default",
    config_root: "",
    env_dir: "",
    config_path: "",
    database_path: "",
    ssh_config_path: "",
    default_user: "root",
    default_port: 22,
    search_mode: "bayesian",
    log_level: "info",
    auto_save_history: true,
    max_history_size: 1000,
  };
}

export function createDefaultDesktopSettings(): DesktopSettings {
  return {
    theme: "dark",
    density: "comfortable",
    auto_start_agent: false,
    custom_agent_socket: "",
    kerberos_warn_minutes: 15,
    monitor_kerberos: true,
    default_user: "root",
    default_port: 22,
    fuzzy_search: false,
    default_key_path: "",
    timezone: "system",
    terminal_font_family: DEFAULT_TERMINAL_FONT_FAMILY,
    terminal_font_size: 13,
    terminal_line_height: 1.18,
    terminal_cursor_style: "block",
    terminal_cursor_blink: true,
    terminal_copy_on_select: false,
    terminal_smart_copy: false,
    terminal_scrollback: 10000,
    sftp_show_hidden_files: true,
    sftp_default_remote_path: "/",
    enable_sftp: true,
    record_sessions: false,
    record_tags: [],
  };
}

export function parseLoadedSettings(loaded: Record<string, unknown>): DesktopSettings {
  return {
    theme: normalizeTheme((loaded.theme as string) || "dark"),
    auto_start_agent: Boolean(loaded.auto_start_agent),
    density: (loaded.density as "compact" | "comfortable" | "spacious") || "comfortable",
    custom_agent_socket: (loaded.custom_agent_socket as string) || "",
    kerberos_warn_minutes: Number(loaded.kerberos_warn_minutes) || 15,
    monitor_kerberos: loaded.monitor_kerberos !== false,
    default_user: (loaded.default_user as string) || "root",
    default_port: (loaded.default_port as number) || 22,
    fuzzy_search: Boolean(loaded.fuzzy_search),
    default_key_path: (loaded.default_key_path as string) || "",
    timezone: (loaded.timezone as string) || "system",
    terminal_font_family: (loaded.terminal_font_family as string) || DEFAULT_TERMINAL_FONT_FAMILY,
    terminal_font_size: Number(loaded.terminal_font_size) || 13,
    terminal_line_height: Number(loaded.terminal_line_height) || 1.18,
    terminal_cursor_style: (loaded.terminal_cursor_style as "block" | "bar" | "underline") || "block",
    terminal_cursor_blink: loaded.terminal_cursor_blink !== false,
    terminal_copy_on_select: Boolean(loaded.terminal_copy_on_select),
    terminal_smart_copy: Boolean(loaded.terminal_smart_copy),
    terminal_scrollback: Number(loaded.terminal_scrollback) || 10000,
    sftp_show_hidden_files: loaded.sftp_show_hidden_files !== false,
    sftp_default_remote_path: (loaded.sftp_default_remote_path as string) || "/",
    enable_sftp: loaded.enable_sftp !== false,
    record_sessions: Boolean(loaded.record_sessions),
    record_tags: Array.isArray(loaded.record_tags) ? (loaded.record_tags as string[]) : [],
  };
}

/** Rebuild the tray menu in the background; never blocks the UI flow. */
export function refreshTray() {
  invoke("refresh_tray_menu").catch((e) => console.error("Failed to refresh tray menu", e));
}

/** True while any modal dialog is open (ours or a shared ModalShell/palette). */
export function hasOpenDialog(): boolean {
  return document.querySelector('[role="dialog"][aria-modal="true"], [role="alertdialog"]') !== null;
}

/** The view a digit key opens, or null. */
export function digitView(key: string): AppTab | null {
  if (!/^[1-9]$/.test(key)) return null;
  return VIEW_ORDER[Number(key) - 1] ?? null;
}
