// Managed tunnels

export type TunnelKind = "local" | "remote" | "dynamic";

export interface Tunnel {
  id: string;
  name: string;
  connection_id: string;
  kind: TunnelKind;
  bind_host: string;
  bind_port: number;
  remote_host?: string | null;
  remote_port?: number | null;
  auto_reconnect: boolean;
  description?: string | null;
  created_at: string;
  updated_at: string;
}

export interface SaveTunnelPayload {
  id?: string | null;
  name: string;
  connection_id: string;
  kind: TunnelKind;
  bind_host: string;
  bind_port: number;
  remote_host?: string | null;
  remote_port?: number | null;
  auto_reconnect: boolean;
  description?: string | null;
}

export type TunnelRuntimeState =
  | { state: "stopped" }
  | { state: "starting" }
  | { state: "active"; since: string; active_conns: number }
  | { state: "reconnecting"; attempt: number; next_retry_ms: number; last_error: string }
  | { state: "failed"; reason: string; permanent: boolean };

export interface TunnelStatusEvent {
  tunnel_id: string;
  state: TunnelRuntimeState;
}

// ── Snippets & Runbooks (backend: crates/gui/src/commands/snippets.rs) ─────

export type SnippetRisk = "readonly" | "mutating" | "destructive";

export interface SnippetParam {
  name: string;
  description?: string | null;
  default?: string | null;
  required: boolean;
  choices: string[];
  /** When false (default), values are POSIX single-quoted on substitution. */
  raw: boolean;
}

export interface SnippetItem {
  id: string;
  name: string;
  description?: string | null;
  body: string;
  params: SnippetParam[];
  tags: string[];
  risk: SnippetRisk;
  usage_count: number;
  last_used?: string | null;
  created_at: string;
  updated_at: string;
}

export interface SaveSnippetInput {
  id?: string | null;
  name: string;
  description?: string | null;
  body: string;
  params: SnippetParam[];
  tags: string[];
  risk: SnippetRisk;
}

export interface SnippetPreview {
  snippet_id: string;
  snippet_name: string;
  rendered: string;
  risk: SnippetRisk;
  target_count: number;
  requires_confirmation: boolean;
  raw_params_used: string[];
}
