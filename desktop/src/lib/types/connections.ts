export interface Connection {
  id: string;
  name: string;
  host: string;
  user: string;
  port: number;
  bastion?: string;
  bastion_user?: string;
  use_kerberos: boolean;
  /** `ssh -A`: hand the local ssh-agent to the host. Opt-in, per connection. */
  forward_agent: boolean;
  /** Route changes a team sync made, waiting for the user to confirm them. */
  pending_change?: PendingChange | null;
  key_path?: string;
  created_at: string;
  last_used?: string;
  tags: string[];
  source_id?: string;
  external_id?: string;
  stale_since?: string;
}

export interface RouteValues {
  host: string;
  port: number;
  user: string;
  bastion?: string;
  bastion_user?: string;
  use_kerberos: boolean;
}

export interface PendingChange {
  detected_at: string;
  previous: RouteValues;
}

// "team" sources are bssh Teams vaults: created and synced by `bssh teams`, never added here.
export type SourceKind =
  | "ssh-config"
  | "ansible"
  | "tailscale"
  | "aws"
  | "gcp"
  | "terraform"
  | "kubernetes"
  | "azure"
  | "hetzner"
  | "digitalocean"
  | "team";

export interface Source {
  id: string;
  name: string;
  kind: SourceKind;
  config: Record<string, unknown>;
  created_at: string;
  last_sync_at?: string;
  last_sync_error?: string;
  hosts?: number;
  stale?: number;
}

export interface SyncReport {
  added: number;
  updated: number;
  stale: number;
  unstaled: number;
  pruned: number;
  skipped_invalid: number;
  renamed: [string, string][];
  duplicates: string[];
  dry_run: boolean;
}

export interface EnvInfo {
  name: string;
  is_active: boolean;
}

export interface SessionHistoryEntry {
  session_id: string;
  connection_name: string;
  started_at: string;
  ended_at?: string;
  status: string | { Error: string };
  exit_code?: number;
  /** chrono::Duration serializes as [seconds, nanoseconds]. */
  duration?: [number, number] | number;
  recording_path?: string;
}

export interface SessionTextHit {
  session_id: string;
  connection_name: string;
  started_at: string;
  snippet: string;
}

export interface ConnectionStats {
  total_connections: number;
  most_used?: Connection;
  recently_used: Connection[];
  by_tag: Record<string, number>;
}

/** Outcome of one local file/directory upload to one host. */
export interface HostUploadResult {
  connectionId: string;
  name: string;
  host: string;
  ok: boolean;
  error?: string | null;
  files: number;
  bytes: number;
  viaScp: boolean;
  /** Final remote path the upload resolved to. */
  remotePath: string;
  elapsedMs: number;
}

/** Streaming event emitted by `upload-event` (tagged by `kind`). */
export type UploadEvent =
  | { kind: "started"; connectionId: string; name: string; host: string }
  | { kind: "progress"; connectionId: string; bytesDone: number; bytesTotal?: number | null }
  | { kind: "finished"; result: HostUploadResult };

/** Payload of the `upload-event` Tauri event. */
export interface UploadEventPayload {
  jobId: string;
  localPath: string;
  event: UploadEvent;
}

/** Payload of the `upload-finished` Tauri event. */
export interface UploadFinishedPayload {
  jobId: string;
  cancelled: boolean;
  results: Array<{ localPath: string; hosts: HostUploadResult[] }>;
  error?: string | null;
}

export interface RankContext {
  cwd?: string | null;
  git_root?: string | null;
  git_branch?: string | null;
  hour?: number | null;
  weekday?: number | null;
  prev_connection_id?: string | null;
  network_context?: string | null;
}

export interface ScoreBreakdown {
  prior: number;
  likelihood: number;
  recency: number;
  success: number;
  repo?: number | null;
  branch?: number | null;
  hour?: number | null;
  weekday?: number | null;
  after_prev?: number | null;
  network?: number | null;
  context_factor: number;
  repo_hits: number;
  branch_hits?: number;
  hour_hits: number;
  weekday_hits?: number;
  after_prev_hits: number;
  network_hits?: number;
  total_w: number;
}

export interface Prediction {
  connection: Connection;
  score: number;
  breakdown: ScoreBreakdown;
}

export interface ConnectionRankExplanation {
  connection_id: string;
  connection_name: string;
  host: string;
  user: string;
  last_used?: string | null;
  query?: string | null;
  score: number;
  rank: number;
  total_connections: number;
  prediction_enabled: boolean;
  capture_cwd: boolean;
  reason: string;
  prev_connection_name?: string | null;
  breakdown: ScoreBreakdown;
  context: RankContext;
}
