export interface DesktopSettings {
  theme: string;
  auto_start_agent: boolean;
  custom_agent_socket: string;
  kerberos_warn_minutes: number;
  monitor_kerberos: boolean;
  default_user: string;
  default_port: number;
  fuzzy_search: boolean;
  default_key_path: string;
  timezone: string;
  onboarding_complete?: boolean;
  terminal_font_family?: string;
  terminal_font_size?: number;
  terminal_line_height?: number;
  terminal_cursor_style?: "block" | "bar" | "underline";
  terminal_cursor_blink?: boolean;
  terminal_copy_on_select?: boolean;
  terminal_smart_copy?: boolean;
  terminal_scrollback?: number;
  sftp_show_hidden_files?: boolean;
  sftp_default_remote_path?: string;
  enable_sftp?: boolean;
  record_sessions?: boolean;
  record_tags?: string[];
  density?: "compact" | "comfortable" | "spacious";
}

export interface WorkspaceInfo {
  active_env: string;
  config_root: string;
  env_dir: string;
  config_path: string;
  database_path: string;
  ssh_config_path?: string | null;
  default_user: string;
  default_port: number;
  search_mode: string;
  log_level: string;
  auto_save_history: boolean;
  max_history_size: number;
}

/** Persistent Console workspace layout preset stored in SQLite (`workspaces`). */
export interface SavedWorkspace {
  id: string;
  name: string;
  description?: string | null;
  layout_json: string;
  created_at: string;
  updated_at: string;
}

export interface OnboardingPayload {
  profile_name: string;
  create_profile: boolean;
  default_user: string;
  default_port: number;
  ssh_config_path?: string | null;
  theme: string;
  auto_start_agent: boolean;
  import_ssh_config: boolean;
  fuzzy_search: boolean;
}

export type AppTab =
  | "connections"
  | "terminals"
  | "sftp"
  | "history"
  | "keys"
  | "audit"
  | "teams"
  | "ai"
  | "settings";
export type NotificationType = "success" | "error" | "info";

export interface UserCertStatus {
  cert_path: string;
  key_id: string;
  principals: string[];
  valid_after: number;
  valid_before: number;
  valid: boolean;
  expired: boolean;
  expiring_soon: boolean;
  /** Positive when valid; negative when expired. */
  seconds_remaining: number;
  summary: string;
}

export interface EnvCertExpiryNotice {
  key_path: string;
  cert_path: string;
  key_id: string;
  principals: string[];
  expired: boolean;
  expiring_soon: boolean;
  seconds_remaining: number;
  valid_before: number;
  summary: string;
  connection_names: string[];
}

export interface SshKeyInfo {
  name: string;
  key_type: string;
  fingerprint: string;
  comment: string;
  public_key_path: string;
  public_key?: string;
  private_key_path?: string;
  private_key_permission: string;
  is_secure: boolean;
  cert_status?: UserCertStatus | null;
}

export interface AuditFinding {
  severity: "critical" | "warning" | "info";
  title: string;
  description: string;
  remediation: string;
}

export interface AuditReport {
  score: number;
  grade: string;
  rating: string;
  findings: AuditFinding[];
  total_critical: number;
  total_warning: number;
  total_info: number;
}

/** Output of `check_update`; null when this build is current. */
export interface UpdateInfo {
  version: string;
  currentVersion: string;
  notes: string | null;
}

/**
 * Who owns updates for this build. `"snap"`: the Snap Store installs them.
 * `"manual"`: raw binary / unified package / source build, updated the way it
 * was installed. `null`: the in-app updater applies.
 */
export type UpdateChannel = "snap" | "manual";
