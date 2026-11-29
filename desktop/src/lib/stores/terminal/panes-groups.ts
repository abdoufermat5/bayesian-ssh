import type { Connection } from "$lib/types";
import { notify } from "$lib/stores/notifications.svelte";
import { paneIds, setSplitRatio, type SplitNode, type SplitSide } from "$lib/utils/split-layout";
import {
  groupAtDrop,
  groupContiguous,
  nextTabGroupColor,
  type TabGroup,
} from "$lib/utils/tab-groups";
import {
  addGroup,
  deleteGroup,
  expandTabGroup,
  findGroup,
  getTabGroups,
  rememberHost,
  setGroupCollapsed,
} from "$lib/stores/tab-groups.svelte";
import {
  findTab,
  fitActiveTerminal,
  leaveSplit,
  placeInSplit,
  setActiveTab,
  splitOf,
  termStore,
  updateShownTerminals,
  type TabState,
} from "./state.svelte";
import { connectSSH, disconnectTab } from "./sessions";

// ---- Split screen ------------------------------------------------------

/** Show `tabId` beside `targetTabId`, on `side` of it, and focus it. */
export function splitTab(tabId: string, targetTabId: string, side: SplitSide) {
  if (tabId === targetTabId || !findTab(tabId) || !findTab(targetTabId)) return;
  placeInSplit(tabId, targetTabId, side);
  if (termStore.activeTabId !== tabId) setActiveTab(tabId);
  else updateShownTerminals();
}

/** Take a tab out of its split; it keeps running as a normal tab. */
export function unsplitTab(tabId: string) {
  if (!splitOf(tabId)) return;
  leaveSplit(tabId);
  updateShownTerminals();
}

export function resizeSplit(splitId: string, ratio: number) {
  termStore.splits = termStore.splits.map((root) => setSplitRatio(root, splitId, ratio));
}

/**
 * Apply reconstructed split trees (e.g. when reopening a saved workspace),
 * detaching participating tabs from any prior splits first so every tab lives
 * in at most one split tree, then focusing `focusTabId`.
 */
export function applyWorkspaceSplits(newSplits: SplitNode[], focusTabId?: string | null) {
  const claimed = new Set<string>();
  const validTrees: SplitNode[] = [];

  for (const tree of newSplits) {
    if (tree.kind !== "split") continue;
    const ids = paneIds(tree);
    if (ids.length < 2) continue;
    if (ids.some((id) => !findTab(id) || claimed.has(id))) continue;
    for (const id of ids) claimed.add(id);
    validTrees.push(tree);
  }

  if (validTrees.length > 0) {
    for (const id of claimed) {
      leaveSplit(id);
    }
    termStore.splits = [...termStore.splits, ...validTrees];
  }

  if (focusTabId && findTab(focusTabId)) {
    if (termStore.activeTabId === focusTabId) {
      updateShownTerminals();
    } else {
      setActiveTab(focusTabId);
    }
  } else {
    updateShownTerminals();
  }
  fitActiveTerminal();
}

// ---- Tab groups --------------------------------------------------------

function assignGroup(tab: TabState, groupId: string | null) {
  const previous = tab.groupId;
  if (previous === groupId) return;
  tab.groupId = groupId;
  const connId = tab.conn?.id;
  if (!connId) return;
  if (groupId) {
    rememberHost(connId, groupId);
  } else if (
    !termStore.tabs.some((t) => t !== tab && t.groupId === previous && t.conn?.id === connId)
  ) {
    rememberHost(connId, null);
  }
}

/** Set a tab's group and move it right after the tabs of `anchorGroupId`. */
function regroupTab(tab: TabState, groupId: string | null, anchorGroupId: string) {
  assignGroup(tab, groupId);
  const rest = termStore.tabs.filter((t) => t !== tab);
  let at = termStore.tabs.indexOf(tab);
  rest.forEach((t, i) => {
    if (t.groupId === anchorGroupId) at = i + 1;
  });
  termStore.tabs = groupContiguous([...rest.slice(0, at), tab, ...rest.slice(at)]);
}

/** Start a group with this tab. Returns the new group's id. */
export function createTabGroup(tabId: string, name = ""): string | undefined {
  if (!findTab(tabId)) return undefined;
  const group: TabGroup = {
    id: crypto.randomUUID(),
    name: name.trim(),
    color: nextTabGroupColor(getTabGroups()),
    collapsed: false,
    hosts: [],
  };
  addGroup(group);
  addTabToGroup(tabId, group.id);
  return group.id;
}

export function addTabToGroup(tabId: string, groupId: string) {
  const tab = findTab(tabId);
  if (!tab || !findGroup(groupId) || tab.groupId === groupId) return;
  regroupTab(tab, groupId, groupId);
  expandTabGroup(groupId);
}

export function removeTabFromGroup(tabId: string) {
  const tab = findTab(tabId);
  if (!tab?.groupId) return;
  regroupTab(tab, null, tab.groupId);
}

/**
 * Move a tab before `beforeTabId` (to the end when null). Dropped inside a
 * group it joins it; dropped outside its own group it leaves it.
 */
export function moveTab(tabId: string, beforeTabId: string | null) {
  const tab = findTab(tabId);
  if (!tab || tabId === beforeTabId) return;
  const rest = termStore.tabs.filter((t) => t !== tab);
  let at = beforeTabId ? rest.findIndex((t) => t.id === beforeTabId) : rest.length;
  if (at < 0) at = rest.length;
  assignGroup(tab, groupAtDrop(tab.groupId, rest[at - 1], rest[at]));
  termStore.tabs = groupContiguous([...rest.slice(0, at), tab, ...rest.slice(at)]);
}

/** Collapsing the active tab's group moves to the nearest tab still in view. */
export function toggleTabGroupCollapsed(groupId: string) {
  const group = findGroup(groupId);
  if (!group) return;
  setGroupCollapsed(groupId, !group.collapsed);
  if (group.collapsed) return;
  const active = findTab(termStore.activeTabId ?? "");
  if (active?.groupId !== groupId) return;
  const at = termStore.tabs.indexOf(active);
  const inView = (t: TabState) => !findGroup(t.groupId)?.collapsed;
  const next =
    termStore.tabs.slice(at + 1).find(inView) ??
    termStore.tabs.slice(0, at).reverse().find(inView);
  if (next) setActiveTab(next.id);
}

/** Dissolve a group: its tabs stay open, the group and its hosts are forgotten. */
export function ungroupTabGroup(groupId: string) {
  for (const tab of termStore.tabs) {
    if (tab.groupId === groupId) tab.groupId = null;
  }
  for (const [sessionId, id] of termStore.awayGroups) {
    if (id === groupId) termStore.awayGroups.delete(sessionId);
  }
  deleteGroup(groupId);
}

/** Close every session of a group. The group keeps its hosts for later. */
export async function closeTabGroup(groupId: string): Promise<void> {
  for (const tab of termStore.tabs.filter((t) => t.groupId === groupId)) {
    await disconnectTab(tab.id);
  }
}

/** Connect to every host a group remembers, each in a new tab of the group. */
export async function openTabGroup(
  groupId: string,
  connections: readonly Connection[],
): Promise<void> {
  const group = findGroup(groupId);
  if (!group) return;
  const hosts = connections.filter((c) => group.hosts.includes(c.id));
  if (hosts.length === 0) {
    notify(`No saved host is left in "${group.name || "this group"}"`, "info");
    return;
  }
  for (const conn of hosts) {
    await connectSSH(conn, { newTab: true });
  }
}
