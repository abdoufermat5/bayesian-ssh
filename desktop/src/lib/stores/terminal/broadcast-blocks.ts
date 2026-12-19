import { invoke } from "@tauri-apps/api/core";
import { notify } from "$lib/stores/notifications.svelte";
import { openFilesAt } from "$lib/stores/filesHost.svelte";
import { copyTextWithFallback } from "$lib/utils/clipboard";
import {
  dispatchPrefillSnippet,
  readBlockCommand,
  readBlockOutput,
  type CommandBlock,
} from "$lib/utils/terminal-blocks";
import { paneIds } from "$lib/utils/split-layout";
import { runtimes } from "$lib/stores/terminal-runtime";
import {
  findTab,
  sanitizeNonExecutingCommand,
  splitOf,
  termStore,
  type BroadcastMode,
  type TerminalHandoffContext,
} from "./state.svelte";
import { isLeftoverEnv } from "$lib/stores/session-env.svelte";

export function toggleTerminalSearch(tabId?: string) {
  const id = tabId ?? termStore.activeTabId;
  if (!id) return;
  const tab = findTab(id);
  if (tab) {
    tab.showSearch = !tab.showSearch;
    if (tab.showSearch) void tab.ensureSearchAddon();
  }
}

export function closeTerminalSearch(tabId?: string) {
  const id = tabId ?? termStore.activeTabId;
  if (!id) return;
  const tab = findTab(id);
  if (tab) tab.showSearch = false;
}

export function setTabHandoffContext(tabId: string, context: TerminalHandoffContext | null): void {
  const tab = findTab(tabId);
  if (tab) tab.handoffContext = context;
}

export function dismissTabHandoffContext(tabId: string): void {
  setTabHandoffContext(tabId, null);
}

/**
 * Type a command into a single terminal tab WITHOUT pressing Enter.
 * Strips all CR/LF characters so the command can never auto-execute.
 */
export async function insertTabCommandWithoutExecute(
  tabId: string,
  command: string,
): Promise<boolean> {
  const tab = findTab(tabId);
  if (!tab) return false;
  const clean = sanitizeNonExecutingCommand(command);
  if (!clean) return false;
  await invoke("write_pty", { sessionId: tabId, data: clean });
  if (tab.handoffContext) {
    tab.handoffContext = { ...tab.handoffContext, prefilled: true };
  }
  runtimes.get(tabId)?.term?.focus();
  return true;
}

/** Return connected tab IDs that currently receive broadcast input. */
export function getBroadcastTargetIds(): string[] {
  if (termStore.broadcastMode === "off" || !termStore.activeTabId) return [];
  let candidateIds: string[] = [];
  if (termStore.broadcastMode === "splits") {
    const activeSplit = splitOf(termStore.activeTabId);
    candidateIds = activeSplit ? paneIds(activeSplit) : [];
  } else if (termStore.broadcastMode === "group") {
    const active = findTab(termStore.activeTabId);
    if (active?.groupId) {
      candidateIds = termStore.tabs.filter((t) => t.groupId === active.groupId).map((t) => t.id);
    }
  }
  return candidateIds.filter((id) => findTab(id)?.status === "connected");
}

export function setBroadcastMode(mode: BroadcastMode): void {
  if (mode === "off") {
    termStore.broadcastMode = "off";
    return;
  }
  termStore.broadcastMode = mode;
  const targets = getBroadcastTargetIds();
  if (targets.length < 2) {
    termStore.broadcastMode = "off";
    notify("Need at least two connected sessions to broadcast input", "info");
    return;
  }
  notify(`Broadcasting input to ${targets.length} connected sessions`, "info");
}

export function stopBroadcast(reason?: string): void {
  if (termStore.broadcastMode === "off") return;
  termStore.broadcastMode = "off";
  if (reason) notify(reason, "info");
}

export function routeTerminalInput(sourceSessionId: string, data: string): void {
  const targets = termStore.broadcastMode !== "off" ? getBroadcastTargetIds() : [];
  const recipients =
    targets.length >= 2 && targets.includes(sourceSessionId) ? targets : [sourceSessionId];
  for (const sessionId of recipients) {
    invoke("write_pty", { sessionId, data }).catch((err) => {
      console.error("write_pty failed:", err);
    });
  }
}

export function dismissTriggerAlert(tabId: string): void {
  const tab = findTab(tabId);
  if (tab) tab.triggerAlert = null;
}

/** Write text to the currently active terminal session (e.g. snippet insertion). */
export async function writeToActiveTerminal(data: string): Promise<boolean> {
  if (!termStore.activeTabId) return false;
  const tab = findTab(termStore.activeTabId);
  if (!tab) return false;
  const term = runtimes.get(tab.id)?.term;
  // Use xterm bracketed paste when inserting non-executing multi-line text so
  // embedded newlines do not immediately execute commands on the remote shell.
  if (term && /[\r\n]/.test(data) && !/[\r\n]$/.test(data)) {
    term.paste(data);
    term.focus();
    return true;
  }
  await invoke("write_pty", { sessionId: tab.id, data });
  term?.focus();
  return true;
}

// ---- OSC 7 / OSC 133 operator ergonomics -------------------------------

/** Jump to Files (SFTP) for a live terminal tab at its last sanitized CWD (or remote $HOME). */
export function browseFilesForTab(tabId: string): boolean {
  const tab = findTab(tabId);
  if (!tab?.conn) return false;
  if (isLeftoverEnv(tab.openedEnv)) {
    notify(
      `This session belongs to profile '${tab.openedEnv}'. Switch back to that profile to browse files.`,
      "error",
    );
    return false;
  }
  openFilesAt(tab.conn.id, tab.lastCwd);
  return true;
}

/** Return the retained OSC 133 command blocks for `tabId` after pruning scrollback-evicted entries. */
export function getTabCommandBlocks(tabId: string): CommandBlock[] {
  const rt = runtimes.get(tabId);
  const tab = findTab(tabId);
  if (!rt) return [];
  const blocks = rt.blocks.getBlocks();
  if (tab) tab.commandBlockCount = rt.blocks.size;
  return blocks;
}

/**
 * Step between OSC 133 command blocks (`Alt+Up` / `Alt+Down`) and scroll xterm smoothly.
 * Returns false on shells that have not emitted OSC 133 so keystrokes pass through silently.
 */
export function navigateCommandBlock(tabId: string, direction: "up" | "down"): boolean {
  const rt = runtimes.get(tabId);
  const tab = findTab(tabId);
  if (!rt?.term) return false;
  rt.blocks.pruneEvicted();
  if (tab) tab.commandBlockCount = rt.blocks.size;
  if (rt.blocks.size === 0) return false;

  const { block, moved } = rt.blocks.navigate(direction);
  if (block) {
    rt.term.scrollToLine(Math.max(0, block.promptRow));
  } else if (moved && direction === "down") {
    rt.term.scrollToBottom();
  }
  return true;
}

/** Copy the latest OSC 133 command line directly from the active xterm buffer. */
export function copyLastCommand(tabId: string): boolean {
  const rt = runtimes.get(tabId);
  const tab = findTab(tabId);
  if (!rt?.term) return false;
  const latest = rt.blocks.getLatest();
  if (tab) tab.commandBlockCount = rt.blocks.size;
  if (!latest) return false;
  const command = readBlockCommand(rt.term, latest);
  if (!command) {
    notify("No command text available for last block", "info");
    return false;
  }
  copyTextWithFallback(command);
  notify("Copied last command", "success");
  return true;
}

/** Copy the latest OSC 133 command output directly from the active xterm buffer. */
export function copyLastOutput(tabId: string): boolean {
  const rt = runtimes.get(tabId);
  const tab = findTab(tabId);
  if (!rt?.term) return false;
  const latest = rt.blocks.getLatest();
  if (tab) tab.commandBlockCount = rt.blocks.size;
  if (!latest) return false;
  const output = readBlockOutput(rt.term, latest);
  if (!output) {
    notify("Last command produced no output", "info");
    return false;
  }
  copyTextWithFallback(output);
  notify("Copied last output", "success");
  return true;
}

/** Dispatch `bssh:prefill-snippet` with the latest OSC 133 command text. */
export function saveLastCommandAsSnippet(tabId: string): boolean {
  const rt = runtimes.get(tabId);
  const tab = findTab(tabId);
  if (!rt?.term) return false;
  const latest = rt.blocks.getLatest();
  if (tab) tab.commandBlockCount = rt.blocks.size;
  if (!latest) return false;
  const command = readBlockCommand(rt.term, latest);
  if (!command) {
    notify("No command text available to save as snippet", "info");
    return false;
  }
  dispatchPrefillSnippet(command);
  notify("Prepared snippet from last command", "info");
  return true;
}
