import type { Tunnel, TunnelKind, TunnelRuntimeState } from "$lib/types";

export function kindBadgeLabel(kind: TunnelKind): string {
  if (kind === "local") return "LOCAL -L";
  if (kind === "remote") return "REMOTE -R";
  return "SOCKS5 -D";
}

export function lampClass(state: TunnelRuntimeState): string {
  switch (state.state) {
    case "active":
      return "lamp lamp-live";
    case "starting":
    case "reconnecting":
      return "lamp lamp-connecting";
    case "failed":
      return "lamp lamp-error";
    default:
      return "lamp";
  }
}

export function statusText(state: TunnelRuntimeState): string {
  switch (state.state) {
    case "active":
      return state.active_conns > 0
        ? `Active (${state.active_conns} conn${state.active_conns === 1 ? "" : "s"})`
        : "Active";
    case "starting":
      return "Starting…";
    case "reconnecting":
      return `Reconnecting (attempt ${state.attempt})`;
    case "failed":
      return `Failed: ${state.reason}`;
    default:
      return "Stopped";
  }
}

export type TunnelFormState = {
  editingId: string | null;
  name: string;
  connectionId: string;
  kind: TunnelKind;
  bindHost: string;
  bindPort: string;
  remoteHost: string;
  remotePort: string;
  autoReconnect: boolean;
  description: string;
  error: string | null;
  show: boolean;
};

export function emptyTunnelForm(connectionId: string): TunnelFormState {
  return {
    editingId: null,
    name: "",
    connectionId,
    kind: "local",
    bindHost: "127.0.0.1",
    bindPort: "5432",
    remoteHost: "127.0.0.1",
    remotePort: "5432",
    autoReconnect: true,
    description: "",
    error: null,
    show: true,
  };
}

export function tunnelToForm(tunnel: Tunnel): TunnelFormState {
  return {
    editingId: tunnel.id,
    name: tunnel.name,
    connectionId: tunnel.connection_id,
    kind: tunnel.kind,
    bindHost: tunnel.bind_host,
    bindPort: String(tunnel.bind_port),
    remoteHost: tunnel.remote_host ?? "127.0.0.1",
    remotePort: tunnel.remote_port != null ? String(tunnel.remote_port) : "",
    autoReconnect: tunnel.auto_reconnect,
    description: tunnel.description ?? "",
    error: null,
    show: true,
  };
}

export function parsePort(raw: string | number | null | undefined): number | null {
  const str = String(raw ?? "").trim();
  if (!str) return null;
  const n = Number(str);
  if (!Number.isInteger(n) || n < 1 || n > 65535) return null;
  return n;
}

export function validateTunnelDraft(input: {
  name: string;
  connectionId: string;
  bindHost: string;
  bindPort: string;
  kind: TunnelKind;
  remoteHost: string;
  remotePort: string;
}):
  | { ok: true; name: string; bindHost: string; bindPort: number; remoteHost: string | null; remotePort: number | null }
  | { ok: false; error: string } {
  const name = input.name.trim();
  if (!name) return { ok: false, error: "Tunnel name is required." };
  if (!input.connectionId) return { ok: false, error: "Select a host connection." };
  const bindHost = input.bindHost.trim();
  if (!bindHost) return { ok: false, error: "Bind host is required." };
  const bindPort = parsePort(input.bindPort);
  if (bindPort === null) return { ok: false, error: "Bind port must be an integer between 1 and 65535." };

  let remoteHost: string | null = null;
  let remotePort: number | null = null;
  if (input.kind !== "dynamic") {
    const rh = input.remoteHost.trim();
    if (!rh) {
      return {
        ok: false,
        error: input.kind === "remote" ? "Local target host is required." : "Remote target host is required.",
      };
    }
    const rp = parsePort(input.remotePort);
    if (rp === null) return { ok: false, error: "Target port must be an integer between 1 and 65535." };
    remoteHost = rh;
    remotePort = rp;
  }

  return { ok: true, name, bindHost, bindPort, remoteHost, remotePort };
}
