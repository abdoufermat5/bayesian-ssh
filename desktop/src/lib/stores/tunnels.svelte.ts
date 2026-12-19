import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  SaveTunnelPayload,
  Tunnel,
  TunnelRuntimeState,
  TunnelStatusEvent,
} from "$lib/types";
import { notify } from "$lib/stores/notifications.svelte";
import { copyTextWithFallback } from "$lib/utils/clipboard";
import {
  getSessionActiveEnv,
  isLeftoverEnv,
  leftoverEnvMessage,
} from "$lib/stores/session-env.svelte";

const STOPPED_STATE: TunnelRuntimeState = { state: "stopped" };

let tunnels = $state.raw<Tunnel[]>([]);
let statuses = $state.raw<Record<string, TunnelRuntimeState>>({});
let loading = $state(false);
let drawerOpen = $state(false);
let filterConnectionId = $state<string | null>(null);
/** Profile that owned each tunnel when it was last seen or started. */
let tunnelOpenedEnv = $state.raw<Record<string, string>>({});
/** Live tunnels from a previous profile, kept visible after a switch. */
let leftoverTunnels = $state.raw<Tunnel[]>([]);

let unlisten: UnlistenFn | null = null;
let starting: Promise<void> | null = null;
let listenerGeneration = 0;

/** True when `bindHost` exposes the tunnel beyond loopback. */
export function isNonLoopbackHost(bindHost: string): boolean {
  const h = bindHost.trim().replace(/^\[|\]$/g, "").toLowerCase();
  return h !== "127.0.0.1" && h !== "::1" && h !== "localhost";
}

/** True when starting this tunnel warrants an explicit exposure confirmation. */
export function requiresExposureWarning(
  tunnel: Pick<Tunnel, "kind" | "bind_host">,
): boolean {
  return tunnel.kind === "remote" || isNonLoopbackHost(tunnel.bind_host);
}

function formatHostForEndpoint(host: string): string {
  const trimmed = host.trim().replace(/^\[|\]$/g, "");
  if (trimmed.includes(":")) return `[${trimmed}]`;
  return trimmed;
}

/**
 * Copyable endpoint string for a tunnel:
 * - dynamic: `socks5://127.0.0.1:<port>` (or custom bind host)
 * - local:   `127.0.0.1:<port>` (or custom bind host)
 * - remote:  `<bind_host>:<port>`
 */
export function tunnelEndpoint(
  tunnel: Pick<Tunnel, "kind" | "bind_host" | "bind_port">,
): string {
  const rawHost = tunnel.bind_host.trim() || "127.0.0.1";
  const connectHost =
    tunnel.kind !== "remote" && (rawHost === "0.0.0.0" || rawHost === "::" || rawHost === "[::]")
      ? "127.0.0.1"
      : rawHost;
  const formatted = formatHostForEndpoint(connectHost);
  if (tunnel.kind === "dynamic") {
    return `socks5://${formatted}:${tunnel.bind_port}`;
  }
  return `${formatted}:${tunnel.bind_port}`;
}

/** Compact route summary for display inside the drawer. */
export function tunnelRouteSummary(tunnel: Tunnel): string {
  const bind = `${formatHostForEndpoint(tunnel.bind_host)}:${tunnel.bind_port}`;
  if (tunnel.kind === "dynamic") {
    return `socks5://${bind}`;
  }
  const targetHost = tunnel.remote_host ? formatHostForEndpoint(tunnel.remote_host) : "?";
  const targetPort = tunnel.remote_port ?? "?";
  if (tunnel.kind === "remote") {
    return `${bind} ← ${targetHost}:${targetPort}`;
  }
  return `${bind} → ${targetHost}:${targetPort}`;
}

export function isTunnelLive(state: TunnelRuntimeState): boolean {
  return (
    state.state === "starting" ||
    state.state === "active" ||
    state.state === "reconnecting"
  );
}

export function getTunnels(): Tunnel[] {
  return tunnels;
}

export function getLeftoverTunnels(): Tunnel[] {
  return leftoverTunnels;
}

/** Live tunnels in this profile plus leftovers still running from another. */
export function countLiveTunnels(): number {
  const liveIds = new Set<string>();
  for (const [id, state] of Object.entries(statuses)) {
    if (isTunnelLive(state)) liveIds.add(id);
  }
  for (const tunnel of leftoverTunnels) liveIds.add(tunnel.id);
  return liveIds.size;
}

export function tunnelOpenedIn(id: string): string | undefined {
  return tunnelOpenedEnv[id];
}

export function isLeftoverTunnel(id: string): boolean {
  return leftoverTunnels.some((t) => t.id === id) || isLeftoverEnv(tunnelOpenedEnv[id]);
}

function stampTunnelEnv(id: string, env = getSessionActiveEnv()) {
  if (tunnelOpenedEnv[id] === env) return;
  tunnelOpenedEnv = { ...tunnelOpenedEnv, [id]: env };
}

function refuseLeftoverTunnel(id: string, action: string): boolean {
  const env = tunnelOpenedEnv[id];
  if (!isLeftoverEnv(env) || !env) return false;
  notify(leftoverEnvMessage(env, action), "error");
  return true;
}

export function isTunnelsLoading(): boolean {
  return loading;
}

export function getTunnelState(id: string): TunnelRuntimeState {
  return statuses[id] ?? STOPPED_STATE;
}

const derivedActiveCount = $derived(
  Object.values(statuses).filter((s) => isTunnelLive(s)).length,
);

export function getActiveTunnelCount(): number {
  return derivedActiveCount;
}

export function isTunnelsDrawerOpen(): boolean {
  return drawerOpen;
}

export function getTunnelsFilterConnectionId(): string | null {
  return filterConnectionId;
}

export function setTunnelsFilterConnectionId(connectionId: string | null) {
  filterConnectionId = connectionId;
}

export function openTunnelsDrawer(connectionId?: string | null) {
  if (connectionId !== undefined) {
    filterConnectionId = connectionId;
  }
  drawerOpen = true;
  void refreshTunnels();
}

export function closeTunnelsDrawer() {
  drawerOpen = false;
}

export function toggleTunnelsDrawer() {
  if (drawerOpen) {
    drawerOpen = false;
  } else {
    openTunnelsDrawer();
  }
}

function applyStatus(tunnelId: string, state: TunnelRuntimeState) {
  if (state.state === "stopped") {
    leftoverTunnels = leftoverTunnels.filter((t) => t.id !== tunnelId);
    if (!(tunnelId in statuses)) return;
    const next = { ...statuses };
    delete next[tunnelId];
    statuses = next;
    return;
  }
  statuses = { ...statuses, [tunnelId]: state };
}

export async function refreshTunnels(): Promise<void> {
  loading = true;
  try {
    const previous = [...tunnels, ...leftoverTunnels];
    const [saved, active] = await Promise.all([
      invoke<Tunnel[]>("list_tunnels"),
      invoke<TunnelStatusEvent[]>("list_active_tunnels"),
    ]);
    tunnels = Array.isArray(saved) ? saved : [];
    const nextStatuses: Record<string, TunnelRuntimeState> = {};
    if (Array.isArray(active)) {
      for (const entry of active) {
        if (entry && entry.state && entry.state.state !== "stopped") {
          nextStatuses[entry.tunnel_id] = entry.state;
        }
      }
    }
    statuses = nextStatuses;
    const currentEnv = getSessionActiveEnv();
    const savedIds = new Set(tunnels.map((t) => t.id));
    for (const tunnel of tunnels) {
      if (!tunnelOpenedEnv[tunnel.id]) stampTunnelEnv(tunnel.id, currentEnv);
    }
    const leftoverById = new Map<string, Tunnel>();
    for (const tunnel of previous) {
      if (savedIds.has(tunnel.id)) continue;
      const live = nextStatuses[tunnel.id];
      if (!live || !isTunnelLive(live)) continue;
      leftoverById.set(tunnel.id, tunnel);
    }
    leftoverTunnels = [...leftoverById.values()];
    if (filterConnectionId && !tunnels.some((t) => t.connection_id === filterConnectionId)) {
      filterConnectionId = null;
    }
  } catch (err) {
    console.error("Failed to load tunnels", err);
  } finally {
    loading = false;
  }
}

/** Subscribe to backend `tunnel-status` events and load initial state. */
export function startTunnels(): Promise<void> {
  if (starting) return starting;
  const gen = ++listenerGeneration;
  const run = (async () => {
    const off = await listen<TunnelStatusEvent>("tunnel-status", (event) => {
      const payload = event.payload;
      if (!payload || !payload.tunnel_id || !payload.state) return;
      applyStatus(payload.tunnel_id, payload.state);
    });
    if (gen !== listenerGeneration) {
      off();
      return;
    }
    unlisten = off;
    await refreshTunnels();
  })().catch((err) => {
    if (starting === run) starting = null;
    console.error("Failed to initialize tunnel listeners", err);
  });
  starting = run;
  return starting;
}

export function stopTunnelListeners() {
  listenerGeneration += 1;
  unlisten?.();
  unlisten = null;
  starting = null;
}

export async function saveTunnel(payload: SaveTunnelPayload): Promise<Tunnel> {
  if (payload.id && refuseLeftoverTunnel(payload.id, "tunnel")) {
    throw new Error(leftoverEnvMessage(tunnelOpenedEnv[payload.id] ?? "", "tunnel"));
  }
  const saved = await invoke<Tunnel>("save_tunnel", { payload });
  stampTunnelEnv(saved.id);
  const exists = tunnels.some((t) => t.id === saved.id);
  tunnels = exists
    ? tunnels
        .map((t) => (t.id === saved.id ? saved : t))
        .sort((a, b) => a.name.localeCompare(b.name))
    : [...tunnels, saved].sort((a, b) => a.name.localeCompare(b.name));
  notify(exists ? `Updated tunnel "${saved.name}"` : `Saved tunnel "${saved.name}"`, "success");
  return saved;
}

export async function deleteTunnel(id: string): Promise<void> {
  if (refuseLeftoverTunnel(id, "tunnel")) {
    throw new Error(leftoverEnvMessage(tunnelOpenedEnv[id] ?? "", "tunnel"));
  }
  const existing = tunnels.find((t) => t.id === id);
  await invoke("delete_tunnel", { id });
  tunnels = tunnels.filter((t) => t.id !== id);
  applyStatus(id, STOPPED_STATE);
  notify(existing ? `Deleted tunnel "${existing.name}"` : "Deleted tunnel", "info");
}

export async function startTunnel(id: string): Promise<TunnelStatusEvent> {
  if (refuseLeftoverTunnel(id, "tunnel")) {
    throw new Error(leftoverEnvMessage(tunnelOpenedEnv[id] ?? "", "tunnel"));
  }
  stampTunnelEnv(id);
  const res = await invoke<TunnelStatusEvent>("start_tunnel", { id });
  if (res?.state) {
    applyStatus(res.tunnel_id, res.state);
  }
  return res;
}

export async function stopTunnel(id: string): Promise<TunnelStatusEvent> {
  const res = await invoke<TunnelStatusEvent>("stop_tunnel", { id });
  applyStatus(id, res?.state ?? STOPPED_STATE);
  leftoverTunnels = leftoverTunnels.filter((t) => t.id !== id);
  return res;
}

export function copyTunnelEndpoint(tunnel: Tunnel): string {
  const endpoint = tunnelEndpoint(tunnel);
  copyTextWithFallback(endpoint);
  notify(`Copied ${endpoint}`, "info");
  return endpoint;
}
