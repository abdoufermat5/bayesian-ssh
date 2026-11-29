// ── bssh AI (backend: crates/gui/src/commands/ai.rs; shapes of crates/cli/src/services/ai/types.rs) ──

export type AiRiskTag =
  | "read"
  | "write"
  | "service-change"
  | "destructive"
  | "privilege"
  | "network"
  | "exfil-risk"
  | "unknown";

export type AiTier = "in-client" | "out-of-band" | "two-person";

export type AiToolName =
  | "list_hosts"
  | "host_info"
  | "observe"
  | "read_file"
  | "search_logs"
  | "run_readonly"
  | "run_many"
  | "propose_change"
  | "apply_change"
  | "edit_file"
  | "service"
  | "run"
  | "undo"
  | "status"
  | "request_access";

export interface AiSimpleCommand {
  program: string;
  args: string[];
  wrappers: string[];
  writes_to: string[];
  tags: AiRiskTag[];
  rule: string | null;
}

export interface AiAnalysis {
  commands: AiSimpleCommand[];
  tags: AiRiskTag[];
  unknown_reason: string | null;
}

export interface AiToolCall {
  run_id: string;
  call_id: string;
  tool: AiToolName;
  host: string | null;
  command: string | null;
  path: string | null;
  /** Raw arguments exactly as the agent sent them. Untrusted. */
  args: unknown;
}

export type AiDecision =
  | { decision: "allow"; reason: string }
  | { decision: "ask"; tier: AiTier; reason: string }
  | { decision: "deny"; reason: string };

export type AiStepAction =
  | { run: { command: string } }
  | { edit_file: { path: string; patch: string } }
  | { service: { unit: string; action: "start" | "stop" | "restart" | "reload" } }
  | { undo: { step: string } };

export interface AiStep {
  id: string;
  host: string | null;
  action: AiStepAction;
}

export interface AiChangePlan {
  change_id: string;
  run_id: string;
  title: string;
  /** Written by the agent: show it labelled "The agent says". */
  reason: string;
  steps: AiStep[];
  verify: AiStep[];
  rollback: AiStep[];
}

export interface AiScope {
  tags: string[];
  hosts: string[];
}

export type AiApprovalSubject =
  | { kind: "call"; call: AiToolCall; analysis: AiAnalysis | null }
  | { kind: "plan"; plan: AiChangePlan; plan_hash: string; analyses: (AiAnalysis | null)[] }
  | { kind: "access"; scope: AiScope; reason: string; duration: string };

export interface AiApprovalRequest {
  request_id: string;
  run_id: string;
  /** MCP client name and version, self-reported. */
  client: string;
  tier: AiTier;
  subject: AiApprovalSubject;
  created_at: string;
  expires_at: string;
}

export interface AiGrant {
  grant_id: string;
  run_id: string | null;
  tool: AiToolName;
  hosts: string;
  target: string | null;
  expires_at: string;
}

export type AiApprovalOutcome =
  | { outcome: "approved"; by: string; channel: string; grant: AiGrant | null }
  | { outcome: "denied"; by: string; reason: string | null }
  | { outcome: "expired" };

export interface AiRedaction {
  kind: string;
  count: number;
}

export type AiEvent =
  | { event: "run_started"; run_id: string; client: string; on_behalf_of: string; policy: string; policy_hash: string }
  | { event: "call"; call: AiToolCall; decision: AiDecision }
  | { event: "approval"; request_id: string; run_id: string; outcome: AiApprovalOutcome }
  | {
      event: "result";
      run_id: string;
      call_id: string;
      exit_code: number | null;
      output_sha256: string;
      redactions: AiRedaction[];
    }
  | {
      event: "change";
      run_id: string;
      change_id: string;
      plan_hash: string;
      applied: boolean;
      undo_point: string | null;
    }
  | { event: "paused"; run_id: string; reason: string }
  | { event: "resumed"; run_id: string; by: string }
  | { event: "run_ended"; run_id: string; reason: string };

/** One event of a run as the desktop received it (`ai_run_events`, `ai://event`). */
export interface AiStoredEvent {
  /** 1-based per run; used to drop duplicates. */
  seq: number;
  /** RFC 3339, when the desktop received it. */
  at: string;
  event: AiEvent;
}

/** `ai_list_runs()` and the `ai://runs` event. */
export interface AiRun {
  run_id: string;
  client: string;
  policy: string;
  started_at: string;
  on_behalf_of: string | null;
  /** Calls seen since the desktop connected. */
  calls: number;
  denied: number;
  pending: AiApprovalRequest[];
  grants: AiGrant[];
  /** The run's socket is open: Stop and approvals work. */
  connected: boolean;
  /** Reason from the run's `run_ended` event. */
  ended: string | null;
  /** The circuit breaker paused the run; Resume clears it. */
  paused: boolean;
  /** Why it paused, shown next to the Resume button. */
  pause_reason?: string | null;
}

/** Agent-to-human terminal handoff request (`ai_list_handoffs`, `ai-handoff`). */
export interface AiHandoff {
  id: string;
  run_id: string;
  agent: string;
  host: string;
  cwd?: string | null;
  summary: string;
  suggested_command?: string | null;
  created_at: string;
}

/** `ai_reports()`: one past run from the audit log. */
export interface AiReportSummary {
  run_id: string;
  client: string | null;
  policy: string | null;
  /** RFC 3339. */
  started: string | null;
  ended: string | null;
  end_reason?: string | null;
  calls: number;
  denials: number;
  changes: number;
  /** Added by the desktop for searching and filtering the list. */
  on_behalf_of?: string | null;
  hosts?: string[];
  approvals?: number;
}

export interface AiReportCall {
  seq: number;
  ts: string;
  call_id: string;
  tool: string;
  host: string | null;
  command: string | null;
  path: string | null;
  decision: "allow" | "ask" | "deny";
  reason: string;
  exit_code: number | null;
  output_sha256: string | null;
  redactions: AiRedaction[];
}

export interface AiReportApproval {
  seq: number;
  ts: string;
  request_id: string;
  outcome: "approved" | "denied" | "expired";
  by: string | null;
  channel: string | null;
  reason: string | null;
}

/** One step of a change as planned and as it ran. */
export interface AiReportStep {
  phase: "step" | "verify" | "undo";
  id: string;
  host: string | null;
  /** In words: the command, `edit /etc/x`, `restart nginx`. */
  action: string;
  /** null: never ran. */
  ok: boolean | null;
  exit_code: number | null;
  error: string | null;
  /** Remote output, redacted and cut. Untrusted text: render as plain text only. */
  output: string | null;
}

export interface AiReportChange {
  seq: number;
  ts: string;
  change_id: string;
  plan_hash: string;
  applied: boolean;
  undo_point: string | null;
  title?: string | null;
  /** Written by the agent: show labelled "The agent says". */
  reason?: string | null;
  approved_by?: string | null;
  approved_channel?: string | null;
  approved_at?: string | null;
  steps_ok?: [number, number] | null;
  checks_ok?: [number, number] | null;
  undone: boolean;
  steps: AiReportStep[];
}

export interface AiReport {
  run_id: string;
  client: string | null;
  on_behalf_of: string | null;
  policy: string | null;
  policy_hash: string | null;
  started: string | null;
  ended: string | null;
  end_reason: string | null;
  hosts: string[];
  calls: AiReportCall[];
  approvals: AiReportApproval[];
  changes: AiReportChange[];
  /** Calls the policy denied, one line each. */
  denials: string[];
  redactions: AiRedaction[];
  circuit_breaker: string[];
  /** Recording file names; show only the count and `bssh ai replay <short run id>`. */
  recordings: string[];
}

export type AiReportFormat = "txt" | "md" | "html" | "pdf" | "json";

export interface AiBudgets {
  calls_per_min: number;
  changes_per_run: number;
  run_ttl: string;
  max_denials_per_min: number;
}

/** `config.ai.policies[name]`. */
export interface AiPolicy {
  profile: "observe" | "operate" | "oncall" | "yolo";
  scope: AiScope;
  approval: {
    default: AiTier;
    in_client: string[];
    two_person: string[];
    two_person_hosts: string[];
  };
  read_paths: string[];
  deny_paths: string[];
  write_paths: string[];
  deny: string[];
  budgets: AiBudgets;
  redact: { vault_secrets: boolean; patterns: string };
  allow_tunnels?: boolean;
}

export interface AiClientStatus {
  id: string;
  label: string;
  config_path: string;
  present: boolean;
  configured: boolean;
}

export interface AiClientInstallResult {
  report: string;
  settings: AiSettingsView;
}

/** `ai_settings()`: configurable view of `config.ai`, built-in defaults and detected clients. */
export interface AiSettingsView {
  policies: Record<string, AiPolicy>;
  record_output: boolean;
  approval_timeout_secs: number;
  /** Inventory sources whose tags may widen scope or allow in-client approval. */
  trusted_tag_sources: string[];
  /** The `config.json` these policies were read from. */
  config_path: string;
  /** Validation warnings per policy name. */
  warnings?: Record<string, string[]>;
  /** Built-in profile defaults (`observe`, `operate`, `oncall`). */
  profile_defaults?: Record<string, AiPolicy>;
  /** Configured inventory source names available to trust. */
  available_sources?: string[];
  /** Supported AI clients detected on this machine. */
  clients?: AiClientStatus[];
}

// AI cleanup

export type AiPruneSelection =
  | { kind: "older_than"; days: number }
  | { kind: "runs"; ids: string[] }
  | { kind: "all" };

export type AiPruneMode = "delete" | "archive" | "wipe";

export interface AiPruneWhat {
  audit: boolean;
  recordings: boolean;
  /** Change backups: the undo points are lost. */
  backups: boolean;
  runs_db: boolean;
}

/** `ai_prune_plan(req)` / `ai_prune(req)` argument. */
export interface AiPruneRequest {
  selection: AiPruneSelection;
  mode: AiPruneMode;
  what: AiPruneWhat;
  /** Archive destination; null = `<ai dir>/archive/<stamp>/`. */
  archive_dir: string | null;
}

export interface AiPrunedRun {
  run_id: string;
  client: string | null;
  started: string | null;
  ended: string | null;
  entries: number;
  recordings: number;
  backup_bytes: number;
}

export interface AiPrunePlan {
  runs: AiPrunedRun[];
  /** Active runs that matched but are skipped. */
  skipped_active: string[];
  entries: number;
  recordings: number;
  bytes: number;
  log_bytes_before: number;
  mode: AiPruneMode;
  archive_dir: string | null;
}

export interface AiPruneOutcome {
  plan: AiPrunePlan;
  log_bytes_after: number;
  archive_dir: string | null;
  /** The audit chain verified after the prune. */
  verify_ok: boolean;
}

/** `ai_storage()`: AI data on disk. */
export interface AiStorage {
  log_bytes: number;
  recordings_bytes: number;
  backups_bytes: number;
  runs_db_bytes: number;
  archives_bytes: number;
  runs: number;
  oldest: string | null;
}
