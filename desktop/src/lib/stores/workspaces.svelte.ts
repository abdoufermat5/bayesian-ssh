import { tick, untrack } from "svelte";
import { invoke } from "@tauri-apps/api/core";
import type { Connection, SavedWorkspace } from "$lib/types";
import { appState } from "$lib/stores/appState.svelte";
import { notify } from "$lib/stores/notifications.svelte";
import {
  addGroup,
  getTabGroups,
  rememberHost,
  setGroupCollapsed,
  setTabGroupColor,
} from "$lib/stores/tab-groups.svelte";
import {
  addTabToGroup,
  applyWorkspaceSplits,
  connectSSH,
  fitActiveTerminal,
  getTerminalState,
  removeTabFromGroup,
  setActiveTab,
} from "$lib/stores/terminal.svelte";
import {
  clampRatio,
  type SplitDirection,
  type SplitNode,
} from "$lib/utils/split-layout";
import {
  TAB_GROUP_COLORS,
  type TabGroup,
  type TabGroupColor,
} from "$lib/utils/tab-groups";

export type WorkspaceSplitNode =
  | { kind: "slot"; slot: string }
  | {
      kind: "split";
      direction: SplitDirection;
      ratio: number;
      first: WorkspaceSplitNode;
      second: WorkspaceSplitNode;
    };

export interface WorkspaceTabEntry {
  slot: string;
  /** Pinned Connection UUID / ID (never an ephemeral PTY session ID). */
  connection_id: string;
  /** Human-readable fallback label used if the host is later deleted. */
  connection_name?: string;
  /** Index into `WorkspaceLayoutV1.groups`, or null when ungrouped. */
  group_index: number | null;
}

export interface WorkspaceGroupEntry {
  name: string;
  color: TabGroupColor;
  collapsed: boolean;
  connection_ids: string[];
}

export interface WorkspaceLayoutV1 {
  version: 1;
  tabs: WorkspaceTabEntry[];
  groups: WorkspaceGroupEntry[];
  splits: WorkspaceSplitNode[];
  active_slot: string | null;
}

export interface WorkspaceLayoutSummary {
  tabs: number;
  hosts: number;
  groups: number;
  splits: number;
}

export interface OpenWorkspaceResult {
  opened: number;
  reused: number;
  missingHosts: string[];
}

let workspaces = $state.raw<SavedWorkspace[]>([]);
let loading = $state(false);
let loaded = $state(false);
let showSaveModal = $state(false);
let loadInFlight: Promise<readonly SavedWorkspace[]> | null = null;
let loadGeneration = 0;

export function getWorkspacesState() {
  return {
    get items(): readonly SavedWorkspace[] {
      return workspaces;
    },
    get loading(): boolean {
      return loading;
    },
    get loaded(): boolean {
      return loaded;
    },
    get showSaveModal(): boolean {
      return showSaveModal;
    },
  };
}

export function openSaveWorkspaceModal(): boolean {
  const layout = captureCurrentLayout();
  if (layout.tabs.length === 0) {
    notify("Open at least one SSH session before saving a workspace", "info");
    return false;
  }
  showSaveModal = true;
  return true;
}

export function closeSaveWorkspaceModal(): void {
  showSaveModal = false;
}

export function loadWorkspaces(force = false): Promise<readonly SavedWorkspace[]> {
  if (loadInFlight && !force) return loadInFlight;
  const gen = ++loadGeneration;
  const req = (async () => {
    loading = true;
    try {
      const items = await invoke<SavedWorkspace[]>("list_workspaces");
      if (gen !== loadGeneration) return untrack(() => workspaces);
      workspaces = Array.isArray(items) ? items : [];
      loaded = true;
    } catch (e: unknown) {
      console.error("Failed to load workspaces:", e);
    } finally {
      if (gen === loadGeneration) loading = false;
    }
    return untrack(() => workspaces);
  })();
  loadInFlight = req;
  void req.finally(() => {
    if (loadInFlight === req) loadInFlight = null;
  });
  return req;
}

function serializeSplitNode(
  node: SplitNode,
  tabToSlot: ReadonlyMap<string, string>,
): WorkspaceSplitNode | null {
  if (node.kind === "pane") {
    const slot = tabToSlot.get(node.tabId);
    return slot ? { kind: "slot", slot } : null;
  }
  const first = serializeSplitNode(node.first, tabToSlot);
  const second = serializeSplitNode(node.second, tabToSlot);
  if (!first) return second;
  if (!second) return first;
  return {
    kind: "split",
    direction: node.direction,
    ratio: clampRatio(node.ratio),
    first,
    second,
  };
}

/**
 * Snapshot the current Console layout into a versioned `WorkspaceLayoutV1`
 * referencing only pinned `connection_id`s (never ephemeral PTY session IDs).
 */
export function captureCurrentLayout(): WorkspaceLayoutV1 {
  const state = getTerminalState();
  const pinnedTabs = state.tabs.filter((t) => Boolean(t.conn?.id));
  const groupsById = new Map(state.groups.map((g) => [g.id, g]));

  const groupIndexById = new Map<string, number>();
  const groups: WorkspaceGroupEntry[] = [];
  const tabToSlot = new Map<string, string>();
  const tabs: WorkspaceTabEntry[] = [];

  for (let i = 0; i < pinnedTabs.length; i += 1) {
    const tab = pinnedTabs[i];
    const conn = tab.conn!;
    const slot = `t${i}`;
    tabToSlot.set(tab.id, slot);

    let groupIndex: number | null = null;
    if (tab.groupId) {
      const existingIdx = groupIndexById.get(tab.groupId);
      if (existingIdx !== undefined) {
        groupIndex = existingIdx;
        if (!groups[existingIdx].connection_ids.includes(conn.id)) {
          groups[existingIdx].connection_ids.push(conn.id);
        }
      } else {
        const groupMeta = groupsById.get(tab.groupId);
        if (groupMeta) {
          groupIndex = groups.length;
          groupIndexById.set(tab.groupId, groupIndex);
          groups.push({
            name: groupMeta.name,
            color: groupMeta.color,
            collapsed: groupMeta.collapsed,
            connection_ids: [conn.id],
          });
        }
      }
    }

    tabs.push({
      slot,
      connection_id: conn.id,
      connection_name: conn.name,
      group_index: groupIndex,
    });
  }

  const splits: WorkspaceSplitNode[] = [];
  for (const root of state.splits) {
    const serialized = serializeSplitNode(root, tabToSlot);
    if (serialized?.kind === "split") {
      splits.push(serialized);
    }
  }

  const activeSlot = state.activeTabId ? (tabToSlot.get(state.activeTabId) ?? null) : null;

  return {
    version: 1,
    tabs,
    groups,
    splits,
    active_slot: activeSlot,
  };
}

function isValidSplitNode(value: unknown): value is WorkspaceSplitNode {
  if (!value || typeof value !== "object") return false;
  const v = value as Record<string, unknown>;
  if (v.kind === "slot") {
    return typeof v.slot === "string" && v.slot.length > 0;
  }
  if (v.kind === "split") {
    return (
      (v.direction === "row" || v.direction === "column") &&
      typeof v.ratio === "number" &&
      Number.isFinite(v.ratio) &&
      isValidSplitNode(v.first) &&
      isValidSplitNode(v.second)
    );
  }
  return false;
}

function normalizeColor(color: unknown): TabGroupColor {
  return TAB_GROUP_COLORS.includes(color as TabGroupColor)
    ? (color as TabGroupColor)
    : "blue";
}

export function parseWorkspaceLayout(layoutJson: string): WorkspaceLayoutV1 | null {
  try {
    const raw: unknown = JSON.parse(layoutJson);
    if (!raw || typeof raw !== "object" || Array.isArray(raw)) return null;
    const obj = raw as Record<string, unknown>;
    if (obj.version !== 1) return null;
    if (!Array.isArray(obj.tabs)) return null;

    const tabs: WorkspaceTabEntry[] = [];
    for (const entry of obj.tabs) {
      if (!entry || typeof entry !== "object") continue;
      const e = entry as Record<string, unknown>;
      if (typeof e.slot !== "string" || !e.slot || typeof e.connection_id !== "string" || !e.connection_id) {
        continue;
      }
      tabs.push({
        slot: e.slot,
        connection_id: e.connection_id,
        connection_name: typeof e.connection_name === "string" ? e.connection_name : undefined,
        group_index:
          typeof e.group_index === "number" && Number.isInteger(e.group_index) && e.group_index >= 0
            ? e.group_index
            : null,
      });
    }

    const groups: WorkspaceGroupEntry[] = [];
    if (Array.isArray(obj.groups)) {
      for (const g of obj.groups) {
        if (!g || typeof g !== "object") continue;
        const entry = g as Record<string, unknown>;
        const connIds = Array.isArray(entry.connection_ids)
          ? entry.connection_ids.filter((id): id is string => typeof id === "string" && id.length > 0)
          : [];
        groups.push({
          name: typeof entry.name === "string" ? entry.name : "",
          color: normalizeColor(entry.color),
          collapsed: Boolean(entry.collapsed),
          connection_ids: connIds,
        });
      }
    }

    const splits: WorkspaceSplitNode[] = Array.isArray(obj.splits)
      ? obj.splits.filter(isValidSplitNode)
      : [];

    const activeSlot = typeof obj.active_slot === "string" ? obj.active_slot : null;

    return {
      version: 1,
      tabs,
      groups,
      splits,
      active_slot: activeSlot,
    };
  } catch {
    return null;
  }
}

const layoutSummaryCache = new Map<string, WorkspaceLayoutSummary>();
const MAX_LAYOUT_SUMMARY_CACHE = 200;

export function summarizeWorkspaceLayout(layoutJson: string): WorkspaceLayoutSummary {
  const cached = layoutSummaryCache.get(layoutJson);
  if (cached) return cached;
  const layout = parseWorkspaceLayout(layoutJson);
  const summary: WorkspaceLayoutSummary = layout
    ? {
        tabs: layout.tabs.length,
        hosts: new Set(layout.tabs.map((t) => t.connection_id)).size,
        groups: layout.groups.length,
        splits: layout.splits.length,
      }
    : { tabs: 0, hosts: 0, groups: 0, splits: 0 };
  if (layoutSummaryCache.size >= MAX_LAYOUT_SUMMARY_CACHE) {
    const oldest = layoutSummaryCache.keys().next().value;
    if (oldest !== undefined) layoutSummaryCache.delete(oldest);
  }
  layoutSummaryCache.set(layoutJson, summary);
  return summary;
}

export function formatWorkspaceSummary(summary: WorkspaceLayoutSummary): string {
  const parts: string[] = [];
  parts.push(`${summary.hosts} ${summary.hosts === 1 ? "host" : "hosts"}`);
  if (summary.tabs !== summary.hosts) {
    parts.push(`${summary.tabs} ${summary.tabs === 1 ? "tab" : "tabs"}`);
  }
  if (summary.splits > 0) {
    parts.push(`${summary.splits} ${summary.splits === 1 ? "split" : "splits"}`);
  }
  if (summary.groups > 0) {
    parts.push(`${summary.groups} ${summary.groups === 1 ? "group" : "groups"}`);
  }
  return parts.join(" · ");
}

export async function saveCurrentWorkspace(
  name: string,
  description?: string | null,
): Promise<SavedWorkspace> {
  const trimmedName = name.trim();
  if (!trimmedName) {
    throw new Error("Workspace name is required.");
  }
  const layout = captureCurrentLayout();
  if (layout.tabs.length === 0) {
    throw new Error("Open at least one SSH session before saving a workspace.");
  }
  const trimmedDesc = description?.trim() || null;
  const saved = await invoke<SavedWorkspace>("save_workspace", {
    name: trimmedName,
    description: trimmedDesc,
    layoutJson: JSON.stringify(layout),
  });
  workspaces = [saved, ...workspaces.filter((w) => w.id !== saved.id && w.name !== saved.name)];
  loaded = true;
  notify(`Saved workspace "${saved.name}"`, "success");
  return saved;
}

export async function deleteWorkspace(nameOrId: string): Promise<void> {
  const target = workspaces.find((w) => w.id === nameOrId || w.name === nameOrId);
  await invoke("delete_workspace", { nameOrId });
  workspaces = workspaces.filter((w) => w.id !== nameOrId && w.name !== nameOrId);
  notify(`Deleted workspace "${target?.name ?? nameOrId}"`, "info");
}

function hydrateSplitNode(
  node: WorkspaceSplitNode,
  slotToTabId: ReadonlyMap<string, string>,
): SplitNode | null {
  if (node.kind === "slot") {
    const tabId = slotToTabId.get(node.slot);
    return tabId ? { kind: "pane", tabId } : null;
  }
  const first = hydrateSplitNode(node.first, slotToTabId);
  const second = hydrateSplitNode(node.second, slotToTabId);
  if (!first) return second;
  if (!second) return first;
  return {
    kind: "split",
    id: crypto.randomUUID(),
    direction: node.direction,
    ratio: clampRatio(node.ratio),
    first,
    second,
  };
}

/**
 * Reopen a saved workspace layout:
 * - Reuses already-open sessions to matching hosts (no duplicate PTY spawn).
 * - Connects missing hosts.
 * - Rebuilds tab groups and split-tree geometry with saved ratios.
 * - Skips deleted/missing hosts with a non-blocking warning toast instead of failing.
 */
export async function openWorkspace(
  ws: SavedWorkspace,
  connections: readonly Connection[],
): Promise<OpenWorkspaceResult> {
  const layout = parseWorkspaceLayout(ws.layout_json);
  if (!layout) {
    notify(`Workspace "${ws.name}" has an unsupported or invalid layout`, "error");
    return { opened: 0, reused: 0, missingHosts: [] };
  }

  const connById = new Map(connections.map((c) => [c.id, c]));
  const hasAnyAvailableHost = layout.tabs.some((entry) => connById.has(entry.connection_id));

  if (hasAnyAvailableHost) {
    appState.activeTab = "terminals";
    await tick();
  }

  // Prepare tab groups referenced by surviving tabs.
  const resolvedGroupIds: Array<string | null> = layout.groups.map((savedGroup) => {
    const survivingHosts = savedGroup.connection_ids.filter((id) => connById.has(id));
    if (survivingHosts.length === 0) return null;

    const trimmedName = savedGroup.name.trim();
    const existing = trimmedName
      ? getTabGroups().find((g) => g.name.trim() === trimmedName)
      : undefined;

    if (existing) {
      setTabGroupColor(existing.id, savedGroup.color);
      for (const hostId of survivingHosts) {
        rememberHost(hostId, existing.id);
      }
      return existing.id;
    }

    const created: TabGroup = {
      id: crypto.randomUUID(),
      name: savedGroup.name,
      color: savedGroup.color,
      collapsed: false,
      hosts: [...survivingHosts],
    };
    addGroup(created);
    return created.id;
  });

  const missingHosts: string[] = [];
  const slotToTabId = new Map<string, string>();
  const claimedTabIds = new Set<string>();
  let opened = 0;
  let reused = 0;

  for (const entry of layout.tabs) {
    const conn = connById.get(entry.connection_id);
    if (!conn) {
      const label = entry.connection_name || entry.connection_id;
      if (!missingHosts.includes(label)) missingHosts.push(label);
      continue;
    }

    const liveTabs = getTerminalState().tabs;
    const reusable = liveTabs.find(
      (t) =>
        t.conn?.id === conn.id &&
        t.openedEnv === appState.activeEnv &&
        (t.status === "connected" || t.status === "connecting") &&
        !claimedTabIds.has(t.id),
    );

    let tabId: string | null;
    if (reusable) {
      tabId = reusable.id;
      reused += 1;
    } else {
      tabId = await connectSSH(conn, { newTab: true });
      if (tabId) opened += 1;
    }

    if (!tabId) continue;
    claimedTabIds.add(tabId);
    slotToTabId.set(entry.slot, tabId);

    const targetGroupId =
      entry.group_index !== null && entry.group_index >= 0 && entry.group_index < resolvedGroupIds.length
        ? resolvedGroupIds[entry.group_index]
        : null;

    if (targetGroupId) {
      addTabToGroup(tabId, targetGroupId);
    } else {
      removeTabFromGroup(tabId);
    }
  }

  const hydratedSplits: SplitNode[] = [];
  for (const splitDef of layout.splits) {
    const hydrated = hydrateSplitNode(splitDef, slotToTabId);
    if (hydrated?.kind === "split") {
      hydratedSplits.push(hydrated);
    }
  }

  const focusTabId =
    (layout.active_slot ? slotToTabId.get(layout.active_slot) : undefined) ??
    slotToTabId.values().next().value ??
    null;

  if (slotToTabId.size > 0) {
    if (hydratedSplits.length > 0) {
      applyWorkspaceSplits(hydratedSplits, focusTabId);
    } else if (focusTabId) {
      setActiveTab(focusTabId);
      requestAnimationFrame(() => fitActiveTerminal());
    }

    // Apply saved collapsed state to restored groups that do not contain the focused tab.
    const focusedTab = focusTabId
      ? getTerminalState().tabs.find((t) => t.id === focusTabId)
      : undefined;
    layout.groups.forEach((savedGroup, idx) => {
      const groupId = resolvedGroupIds[idx];
      if (groupId && savedGroup.collapsed && focusedTab?.groupId !== groupId) {
        setGroupCollapsed(groupId, true);
      }
    });
  }

  if (missingHosts.length > 0) {
    const skippedLabel = `${missingHosts.length} missing ${missingHosts.length === 1 ? "host" : "hosts"} (${missingHosts.join(", ")})`;
    if (slotToTabId.size === 0) {
      notify(`Workspace "${ws.name}" skipped ${skippedLabel} — no hosts left to open`, "info");
    } else {
      notify(`Opened workspace "${ws.name}" — skipped ${skippedLabel}`, "info");
    }
  } else if (reused > 0 && opened > 0) {
    notify(`Opened workspace "${ws.name}" (reused ${reused}, connected ${opened})`, "success");
  } else if (reused > 0) {
    notify(
      `Opened workspace "${ws.name}" (reused ${reused} active ${reused === 1 ? "session" : "sessions"})`,
      "success",
    );
  } else {
    notify(`Opened workspace "${ws.name}"`, "success");
  }

  return { opened, reused, missingHosts };
}
