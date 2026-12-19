import { invoke, Channel } from "@tauri-apps/api/core";
import type { Connection } from "$lib/types";
import { ensureKerberosForConnection } from "$lib/stores/kerberos.svelte";
import { notify } from "$lib/stores/notifications.svelte";
import type { PtyChunk } from "$lib/utils/terminal-xterm";
import { parsePendingChangeError } from "$lib/utils/connect-failure";
import { createRuntime, disposeRuntime, runtimes } from "$lib/stores/terminal-runtime";
import {
  getTerminalFontSize,
  resetTerminalFontSize,
  updateTerminalFontSize,
} from "$lib/stores/terminal-appearance.svelte";
import { expandTabGroup, findGroup, groupForHost } from "$lib/stores/tab-groups.svelte";
import {
  cleanupTabUi,
  failConnect,
  findDetachedSession,
  findTab,
  focusActiveTerminal,
  MAX_CLOSED_TABS,
  removeDetachedSession,
  removePopoutSession,
  sealSessionUi,
  setActiveTab,
  syncActiveSessionCount,
  syncPopoutSessions,
  TabState,
  termStore,
  type ConnectOptions,
  type ReattachSessionPayload,
} from "./state.svelte";
import { deliverPtyOutput, mountReattachedSession, mountTerminalTab } from "./xterm-mount";
import {
  getSessionActiveEnv,
  isLeftoverEnv,
  leftoverEnvMessage,
} from "$lib/stores/session-env.svelte";
import { clarifyCredentialError } from "$lib/errors";

export async function startSession(tab: TabState, conn: Connection): Promise<void> {
  if (isLeftoverEnv(tab.openedEnv)) {
    notify(leftoverEnvMessage(tab.openedEnv, "session"), "error");
    return;
  }
  tab.failure = null;
  tab.status = "connecting";
  tab.connectStartedAt = Date.now();
  tab.lastCwd = null;
  tab.commandBlockCount = 0;
  const rt = createRuntime(tab.id);
  rt.recentOutput = "";
  rt.blocks.clear();
  try {
    const outputChannel = new Channel<PtyChunk>((chunk) => {
      deliverPtyOutput(tab.id, chunk.data, chunk.bytes);
    });
    await invoke("spawn_pty", {
      sessionId: tab.id,
      connectionName: conn.name,
      output: outputChannel,
    });
    if (!findTab(tab.id)) {
      // Cancelled or closed while spawning.
      await invoke("close_pty", { sessionId: tab.id }).catch(() => {});
      return;
    }
    // The tab stays "connecting" until ssh prints something (see deliverPtyOutput):
    // spawn_pty only means the process started, not that the host answered.
    // Resizes during spawn were sent before the PTY existed.
    const live = runtimes.get(tab.id)?.term;
    if (live) termStore.xtermMod?.syncPtySize(tab.id, live);
    await syncActiveSessionCount();
  } catch (e: unknown) {
    if (!findTab(tab.id)) return;
    // A team sync moved this host. Never connect until the user has seen
    // the old and the new route and accepted it.
    const pending = parsePendingChangeError(e);
    if (pending) {
      termStore.pendingChange = {
        tabId: tab.id,
        connection: conn,
        changes: pending.changes,
        detectedAt: pending.detected_at,
      };
      failConnect(tab, {
        title: `"${conn.name}" was changed by a team sync`,
        hint: "Confirm the new host, bastion and credentials before connecting.",
        detail: pending.changes.join("\n"),
      });
      return;
    }
    const message = clarifyCredentialError(e);
    failConnect(tab, {
      title: `Couldn't start the session to ${conn.name}`,
      hint: "The app couldn't start ssh for this host:",
      detail: message,
    });
  }
}

/** Accept the pending team-sync change and retry the blocked connection. */
export async function acceptPendingChange(): Promise<void> {
  const prompt = termStore.pendingChange;
  if (!prompt) return;
  termStore.pendingChange = null;
  try {
    await invoke("confirm_connection_change", { idOrName: prompt.connection.name });
  } catch (e: unknown) {
    notify(`Failed to confirm the change: ${String(e)}`, "error");
    return;
  }
  const tab = findTab(prompt.tabId);
  if (tab) await startSession(tab, prompt.connection);
}

/** Keep the change unconfirmed: the tab stays in its error state. */
export function dismissPendingChange(): void {
  termStore.pendingChange = null;
}

/**
 * Connect to a host. Without `newTab`, a tab already open (or connecting) to
 * the same host is brought forward instead of starting a second session.
 * Returns the focused or newly-created tab ID, or `null` if cancelled/closed.
 */
export async function connectSSH(
  conn: Connection,
  options: ConnectOptions = {},
): Promise<string | null> {
  if (!options.newTab && !options.split) {
    const open = termStore.tabs.find(
      (t) =>
        t.conn?.id === conn.id &&
        t.openedEnv === getSessionActiveEnv() &&
        (t.status === "connected" || t.status === "connecting"),
    );
    if (open) {
      setActiveTab(open.id);
      requestAnimationFrame(() => focusActiveTerminal());
      return open.id;
    }
  }

  const allowed = await ensureKerberosForConnection(conn);
  if (!allowed) return null;

  const tabId = crypto.randomUUID().replace(/-/g, "").slice(0, 12);
  const newTab = new TabState(tabId, conn.name, conn.name, "connecting", conn);
  // A host remembered by a group opens in it.
  newTab.groupId = groupForHost(conn.id);
  if (newTab.groupId) expandTabGroup(newTab.groupId);

  const target = options.split ? termStore.activeTabId : null;
  const term = await mountTerminalTab(
    newTab,
    target && options.split ? { split: { targetId: target, side: options.split } } : undefined,
  );
  // Closed before the terminal finished mounting.
  if (!term) return null;

  await startSession(newTab, conn);
  return findTab(tabId) ? tabId : null;
}

/** Try the same host again in the same tab, after a failed connect or unexpected drop.
 *  Always runs the non-interactive Kerberos ticket check first so expired tickets
 *  prompt for renewal instead of looping against a bastion or KDC. */
export async function retryConnect(tabId: string): Promise<void> {
  const tab = findTab(tabId);
  if (!tab?.conn || (tab.status !== "error" && tab.status !== "exited")) return;
  if (isLeftoverEnv(tab.openedEnv)) {
    notify(leftoverEnvMessage(tab.openedEnv, "session"), "error");
    return;
  }
  const allowed = await ensureKerberosForConnection(tab.conn);
  if (!allowed) return;
  tab.disconnectedUnexpectedly = false;
  tab.triggerAlert = null;
  runtimes.get(tabId)?.term?.reset();
  await startSession(tab, tab.conn);
  runtimes.get(tabId)?.term?.focus();
}

/** Abort a connection that is still in progress and close its tab. */
export async function cancelConnect(tabId: string): Promise<void> {
  const tab = findTab(tabId);
  if (!tab || tab.status !== "connecting") return;
  cleanupTabUi(tabId);
  try {
    await invoke("close_pty", { sessionId: tabId });
  } catch {
    // Not spawned yet; startSession closes it when spawn_pty returns.
  }
  await syncActiveSessionCount();
}

/** Reopen the most recently closed tab's host in a new tab. */
export async function reopenClosedTab(): Promise<void> {
  const conn = termStore.closedTabs.pop();
  if (!conn) {
    notify("No closed tab to reopen", "info");
    return;
  }
  await connectSSH(conn, { newTab: true });
}

/** Next/previous tab, skipping tabs hidden in a collapsed group. */
function cycleTab(step: 1 | -1) {
  const reachable = termStore.tabs.filter(
    (t) => t.id === termStore.activeTabId || !findGroup(t.groupId)?.collapsed,
  );
  if (reachable.length < 2) return;
  const index = reachable.findIndex((t) => t.id === termStore.activeTabId);
  const next = reachable[(index + step + reachable.length) % reachable.length];
  setActiveTab(next.id);
}

/**
 * Run a TERMINAL_SHORTCUTS action. Returns false when it does not apply, so
 * the key reaches the shell (Esc with nothing connecting).
 */
export function runTerminalShortcut(id: string): boolean {
  switch (id) {
    case "term-next-tab":
      cycleTab(1);
      return true;
    case "term-prev-tab":
      cycleTab(-1);
      return true;
    case "term-close-tab":
      if (termStore.activeTabId) void disconnectTab(termStore.activeTabId);
      return true;
    case "term-reopen-tab":
      void reopenClosedTab();
      return true;
    case "term-zoom-in":
      updateTerminalFontSize(getTerminalFontSize() + 1);
      return true;
    case "term-zoom-out":
      updateTerminalFontSize(getTerminalFontSize() - 1);
      return true;
    case "term-zoom-reset":
      resetTerminalFontSize();
      return true;
    case "term-cancel": {
      const tab = termStore.activeTabId ? findTab(termStore.activeTabId) : undefined;
      if (tab?.status !== "connecting") return false;
      void cancelConnect(tab.id);
      return true;
    }
    default:
      return false;
  }
}

termStore.shortcutHandler = runTerminalShortcut;

export async function detachTab(tabId: string): Promise<void> {
  const tab = findTab(tabId);
  if (!tab) return;

  const rt = runtimes.get(tabId);
  const snapshot = rt?.term ? ((await termStore.xtermMod?.snapshotTerminal(rt.term)) ?? null) : null;
  await sealSessionUi(tabId);
  try {
    await invoke("detach_pty", { sessionId: tabId, snapshot });
  } catch (e: unknown) {
    // Session is already gone — don't leave a ghost tab behind.
    cleanupTabUi(tabId);
    notify(`Failed to detach "${tab.name}": ${String(e)}`, "error");
    return;
  }

  if (tab.groupId) termStore.awayGroups.set(tab.id, tab.groupId);
  cleanupTabUi(tabId);

  termStore.detachedSessions = [
    ...termStore.detachedSessions,
    {
      id: tab.id,
      name: tab.name,
      connectionName: tab.connectionName,
      openedEnv: tab.openedEnv,
    },
  ];
  notify(`"${tab.name}" is running in the background — your program is still active`, "info");
  await syncActiveSessionCount();
}

export async function popOutTab(tabId: string): Promise<void> {
  const tab = findTab(tabId);
  if (!tab) return;

  const rt = runtimes.get(tabId);
  const snapshot = rt?.term ? ((await termStore.xtermMod?.snapshotTerminal(rt.term)) ?? null) : null;
  await sealSessionUi(tabId);
  try {
    await invoke("open_terminal_window", { sessionId: tabId, title: tab.name, snapshot });
  } catch (e: unknown) {
    // Window could not be created — keep the tab so the session stays usable.
    notify(`Failed to open terminal window: ${String(e)}`, "error");
    return;
  }
  if (tab.groupId) termStore.awayGroups.set(tab.id, tab.groupId);
  cleanupTabUi(tabId);
  notify(`"${tab.name}" opened in a separate window — session continues`, "info");
  await syncPopoutSessions();
  await syncActiveSessionCount();
}

export async function popOutDetachedSession(sessionId: string): Promise<void> {
  const session = findDetachedSession(sessionId);
  if (!session) return;

  try {
    await invoke("open_terminal_window", { sessionId, title: session.name, snapshot: null });
  } catch (e: unknown) {
    notify(`Failed to open terminal window: ${String(e)}`, "error");
    return;
  }
  removeDetachedSession(sessionId);
  await syncPopoutSessions();
  await syncActiveSessionCount();
}

export async function terminateAllDetachedSessions(): Promise<void> {
  for (const session of [...termStore.detachedSessions]) {
    await terminateDetachedSession(session.id);
  }
  await syncActiveSessionCount();
}

export async function reattachSession(sessionId: string): Promise<void> {
  if (findTab(sessionId)) {
    setActiveTab(sessionId);
    return;
  }

  const detached = findDetachedSession(sessionId);
  if (!detached) {
    throw new Error("Detached session not found.");
  }
  createRuntime(sessionId);
  try {
    const outputChannel = new Channel<PtyChunk>((chunk) => {
      deliverPtyOutput(sessionId, chunk.data, chunk.bytes);
    });
    const info = await invoke<ReattachSessionPayload>("reattach_pty", {
      sessionId,
      output: outputChannel,
    });
    removeDetachedSession(sessionId);
    await mountReattachedSession(info);
    notify(`"${info.connection_name}" reattached — output restored`, "success");
    await syncActiveSessionCount();
  } catch (e: unknown) {
    disposeRuntime(sessionId);
    throw e;
  }
}

export async function dockPopoutSession(sessionId: string): Promise<void> {
  const popout = termStore.popoutSessions.find((s) => s.id === sessionId);
  if (!popout) {
    throw new Error("Pop-out session not found.");
  }

  await invoke("dock_popout_session", {
    sessionId,
    windowLabel: popout.windowLabel,
    snapshot: null,
  });
}

export async function focusPopoutSession(sessionId: string): Promise<void> {
  try {
    await invoke("focus_terminal_window", { sessionId });
  } catch (e: unknown) {
    notify(`Failed to focus terminal window: ${String(e)}`, "error");
  }
}

export async function terminatePopoutSession(sessionId: string): Promise<void> {
  try {
    await invoke("close_pty", { sessionId });
  } catch {
    // Session may already be closed.
  }
  termStore.awayGroups.delete(sessionId);
  removePopoutSession(sessionId);
  await syncActiveSessionCount();
}

export async function terminateDetachedSession(sessionId: string): Promise<void> {
  try {
    await invoke("close_pty", { sessionId });
  } catch {
    // Session may already be closed.
  }
  termStore.awayGroups.delete(sessionId);
  removeDetachedSession(sessionId);
  await syncActiveSessionCount();
}

export async function disconnectTab(tabId: string): Promise<void> {
  const conn = findTab(tabId)?.conn;
  if (conn) {
    termStore.closedTabs.push(conn);
    if (termStore.closedTabs.length > MAX_CLOSED_TABS) termStore.closedTabs.shift();
  }
  try {
    await invoke("close_pty", { sessionId: tabId });
  } catch {
    // Session may already be closed.
  }

  cleanupTabUi(tabId);
  removeDetachedSession(tabId);
  await syncActiveSessionCount();
}

export async function closeAllTabs(): Promise<number> {
  const count = await invoke<number>("close_all_ptys");
  for (const id of [...runtimes.keys()]) disposeRuntime(id);
  termStore.tabs = [];
  termStore.splits = [];
  termStore.shownIds = [];
  termStore.awayGroups.clear();
  termStore.detachedSessions = [];
  termStore.popoutSessions = [];
  termStore.activeTabId = null;
  termStore.activeSessionCount = 0;
  return count;
}
