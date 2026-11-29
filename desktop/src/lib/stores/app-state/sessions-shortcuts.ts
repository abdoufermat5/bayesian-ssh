import { tick } from "svelte";
import { invoke } from "@tauri-apps/api/core";
import type { AiHandoff, Connection } from "$lib/types";
import { notify } from "$lib/stores/notifications.svelte";
import { isTerminalFocused } from "$lib/utils/terminal-focus";
import { viewEnabled } from "$lib/viewMeta";
import {
  closeAllTabs,
  connectSSH,
  type ConnectOptions,
  dockPopoutSession,
  fitActiveTerminal,
  focusActiveTerminal,
  getTerminalState,
  reattachSession,
  sanitizeNonExecutingCommand,
  setTabHandoffContext,
  terminateAllDetachedSessions,
  terminatePopoutSession,
} from "$lib/stores/terminal.svelte";
import {
  getTerminalFontSize,
  updateTerminalFontSize,
} from "$lib/stores/terminal-appearance.svelte";
import type { AppStateStore } from "../appState.svelte";
import { digitView, hasOpenDialog } from "./defaults";

const terminalState = getTerminalState();

export function goToTerminals(store: AppStateStore) {
  // Nothing to reveal without a session (open or away): the Console's home
  // is the host list.
  store.activeTab =
    terminalState.count === 0 && terminalState.externalSessionCount === 0 ? "connections" : "terminals";
  requestAnimationFrame(() => {
    fitActiveTerminal();
    focusActiveTerminal();
  });
}

export async function handleSessionReattach(store: AppStateStore, sessionId: string) {
  try {
    await reattachSession(sessionId);
    store.showSessionManager = false;
    store.goToTerminals();
  } catch (e: unknown) {
    notify(String(e), "error");
  }
}

export async function handleSessionDock(store: AppStateStore, sessionId: string) {
  try {
    await dockPopoutSession(sessionId);
    store.showSessionManager = false;
    store.goToTerminals();
  } catch (e: unknown) {
    notify(String(e), "error");
  }
}

export async function handleTerminateAllSessions() {
  await terminateAllDetachedSessions();
  for (const session of [...terminalState.popoutSessions]) {
    await terminatePopoutSession(session.id);
  }
}

export async function handleConnect(
  store: AppStateStore,
  conn: Connection,
  options: ConnectOptions = {},
) {
  store.activeTab = "terminals";
  await tick();
  try {
    await connectSSH(conn, options);
    requestAnimationFrame(() => fitActiveTerminal());
  } catch (e: unknown) {
    notify(String(e), "error");
  }
}

export async function openHandoffInConsole(
  store: AppStateStore,
  handoff: AiHandoff,
): Promise<boolean> {
  const conn =
    store.allConnections.find((c) => c.name === handoff.host) ??
    store.allConnections.find((c) => c.host === handoff.host) ??
    store.allConnections.find(
      (c) =>
        c.name.toLowerCase() === handoff.host.toLowerCase() ||
        c.host.toLowerCase() === handoff.host.toLowerCase(),
    );
  if (!conn) {
    notify(`Could not find saved host "${handoff.host}" for handoff.`, "error");
    return false;
  }
  store.activeTab = "terminals";
  await tick();
  try {
    const tabId = await connectSSH(conn);
    if (tabId) {
      setTabHandoffContext(tabId, {
        handoffId: handoff.id,
        agent: handoff.agent,
        host: handoff.host,
        summary: handoff.summary,
        cwd: handoff.cwd ?? null,
        suggestedCommand: handoff.suggested_command
          ? sanitizeNonExecutingCommand(handoff.suggested_command)
          : null,
        prefilled: false,
      });
    }
    requestAnimationFrame(() => fitActiveTerminal());
    return Boolean(tabId);
  } catch (e: unknown) {
    notify(String(e), "error");
    return false;
  }
}

export async function terminateAllSessions(store: AppStateStore) {
  let count: number;
  try {
    count = await closeAllTabs();
  } catch (e: unknown) {
    notify(`Failed to close sessions: ${e}`, "error");
    return;
  }
  if (count === 0) return;

  await store.loadHistory();
  await store.loadStats();
  notify(`Closed ${count} active session${count === 1 ? "" : "s"}`, "success");
}

export function requestCloseAllSessions(store: AppStateStore) {
  const count = terminalState.totalSessionCount;
  if (count === 0) return;

  if (count === 1) {
    void store.terminateAllSessions();
    return;
  }

  store.promptDelete(
    `${count} active or detached sessions`,
    "Every open SSH terminal will be disconnected immediately.",
    store.terminateAllSessions,
    {
      title: "Close all sessions",
      confirmLabel: "Close all",
      warning: "Unsaved work in remote shells may be lost.",
    },
  );
}

export function requestQuitApp(store: AppStateStore) {
  const count = terminalState.totalSessionCount;
  const quit = async () => {
    try {
      await invoke("quit_app");
    } catch (e: unknown) {
      notify(`Failed to quit: ${e}`, "error");
    }
  };

  if (count === 0) {
    void quit();
    return;
  }

  store.promptDelete(
    "Bayesian SSH",
    count === 1
      ? "1 active session will be closed and the application will exit."
      : `${count} active sessions will be closed and the application will exit.`,
    quit,
    {
      title: "Quit application",
      confirmLabel: "Quit",
      warning: "Unsaved work in remote shells may be lost.",
    },
  );
}

export function handleGlobalKeydown(store: AppStateStore, e: KeyboardEvent) {
  if (store.showOnboarding) return;

  const isEditing =
    document.activeElement?.tagName === "INPUT" ||
    document.activeElement?.tagName === "TEXTAREA" ||
    document.activeElement?.getAttribute("contenteditable") === "true";

  // Escape closes open modals or clears search
  if (e.key === "Escape") {
    if (store.showModal || store.showEnvModal || store.showAgentModal || store.showDeleteConfirm) {
      store.showModal = false;
      store.showEnvModal = false;
      store.showAgentModal = false;
      store.showDeleteConfirm = false;
      return;
    }
    if (store.searchQuery) {
      store.searchQuery = "";
      (document.activeElement as HTMLElement)?.blur();
      return;
    }
  }

  if (
    store.showModal ||
    store.showEnvModal ||
    store.showAgentModal ||
    store.showDeleteConfirm ||
    hasOpenDialog()
  ) {
    return;
  }

  // Settings: Ctrl/Cmd+, from anywhere, including text fields and terminals.
  if ((e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && (e.key === "," || e.code === "Comma")) {
    e.preventDefault();
    store.handleTabChange("settings");
    return;
  }

  if (store.activeTab === "terminals" && !isTerminalFocused()) {
    if ((e.ctrlKey || e.metaKey) && (e.key === "=" || e.key === "+")) {
      e.preventDefault();
      updateTerminalFontSize(getTerminalFontSize() + 1);
      return;
    }
    if ((e.ctrlKey || e.metaKey) && e.key === "-") {
      e.preventDefault();
      updateTerminalFontSize(getTerminalFontSize() - 1);
      return;
    }
    if ((e.ctrlKey || e.metaKey) && e.key === "0") {
      e.preventDefault();
      updateTerminalFontSize(13);
      return;
    }
  }

  // Focus the host filter: '/' (when not editing input & not in terminal).
  // Ctrl/Cmd+K opens the command palette; that is handled in +page.svelte.
  if (!isTerminalFocused() && e.key === "/" && !isEditing) {
    e.preventDefault();
    const searchInput = document.querySelector(".search-input") as HTMLInputElement;
    if (searchInput) {
      searchInput.focus();
      searchInput.select();
    }
    return;
  }

  // Open Add Connection Modal: 'N' / 'n' (when not editing input & not in terminal) OR 'Ctrl+N' / 'Cmd+N'
  if (
    !isTerminalFocused() &&
    (((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "n") ||
      ((e.key === "n" || e.key === "N") && !isEditing))
  ) {
    e.preventDefault();
    store.openAddModal();
    return;
  }

  // View digits follow VIEW_ORDER; never while typing, in a terminal or in a dialog.
  if (!isTerminalFocused() && !isEditing && !e.ctrlKey && !e.metaKey && !e.altKey) {
    const view = digitView(e.key);
    if (view && viewEnabled(view, store.settings)) {
      e.preventDefault();
      store.handleTabChange(view);
      return;
    }
  }
}
