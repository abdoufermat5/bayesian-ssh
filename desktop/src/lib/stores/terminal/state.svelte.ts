import { invoke } from "@tauri-apps/api/core";
import type { Terminal } from "@xterm/xterm";
import type { SearchAddon } from "@xterm/addon-search";
import type { Connection } from "$lib/types";
import {
  containsPane,
  insertPane,
  paneIds,
  removePane,
  type SplitNode,
  type SplitSide,
} from "$lib/utils/split-layout";
import { setWindowProgress, type ProgressState } from "$lib/utils/window-signals";
import type { ConnectFailure } from "$lib/utils/connect-failure";
import {
  disposeRuntime,
  flushRuntime,
  runtimes,
  scheduleFit,
  setBlinkSuspended,
} from "$lib/stores/terminal-runtime";
import { expandTabGroup } from "$lib/stores/tab-groups.svelte";
import {
  getSessionActiveEnv,
  rememberSessionEnv,
  sessionOpenedEnv,
} from "$lib/stores/session-env.svelte";

export type TerminalTabStatus = "connecting" | "connected" | "exited" | "error";
export type BroadcastMode = "off" | "splits" | "group";

export const TRIGGER_NOTIFY_COOLDOWN_MS = 10_000;
/** ssh exits with 255 for its own errors; one that ends this soon never connected. */
export const SSH_ERROR_EXIT = 255;
export const CONNECT_WINDOW_MS = 30_000;
export const MAX_CLOSED_TABS = 10;

export interface PendingChangePrompt {
  tabId: string;
  connection: Connection;
  changes: string[];
  detectedAt: string;
}

export interface TerminalHandoffContext {
  handoffId: string;
  agent: string;
  host: string;
  summary: string;
  cwd: string | null;
  suggestedCommand: string | null;
  prefilled: boolean;
}

/** Reactive tab metadata. The xterm runtime lives outside reactivity. */
export interface TerminalTab {
  readonly id: string;
  readonly name: string;
  readonly connectionName: string;
  /** In-terminal search bar open. */
  showSearch: boolean;
  status: TerminalTabStatus;
  /** Host this tab connects to; absent for re-attached sessions. */
  readonly conn: Connection | undefined;
  /** Profile that was active when this session was opened. */
  readonly openedEnv: string;
  /** Tab group this tab belongs to, if any. */
  readonly groupId: string | null;
  /** When the current connection attempt started (ms since epoch). */
  connectStartedAt: number;
  /** Set when status is "error". */
  failure: ConnectFailure | null;
  /** xterm instance mounted and usable. */
  ready: boolean;
  /** Live xterm instance (non-reactive lookup; check `ready` in templates). */
  readonly term: Terminal | undefined;
  readonly searchAddon: SearchAddon | undefined;
  ensureSearchAddon(): Promise<SearchAddon | undefined>;
  remoteTitle: string | null;
  /** Sanitized remote working directory reported via OSC 7. */
  lastCwd: string | null;
  /** Alias for `lastCwd` preserved for existing consumers. */
  remoteCwd: string | null;
  /** Number of tracked OSC 133 command blocks currently retained in scrollback. */
  commandBlockCount: number;
  lastExitCode: number | null;
  triggerAlert: string | null;
  disconnectedUnexpectedly: boolean;
  bell: boolean;
  progress: { state: ProgressState; value: number } | null;
  handoffContext: TerminalHandoffContext | null;
}

export interface DetachedSession {
  id: string;
  name: string;
  connectionName: string;
  openedEnv: string;
}

export interface PopoutSession {
  id: string;
  name: string;
  connectionName: string;
  windowLabel: string;
  openedEnv: string;
}

export interface ConnectOptions {
  /** Always start a new session, even when one to this host is open. */
  newTab?: boolean;
  /** Open the new session beside the active tab, on this side. Implies `newTab`. */
  split?: SplitSide;
}

export interface ReattachSessionPayload {
  session_id: string;
  connection_name: string;
  buffered_output: string;
}

export type HistoryCallback = () => void | Promise<void>;
export type TerminalXtermModule = typeof import("$lib/utils/terminal-xterm");

export class TabState implements TerminalTab {
  readonly id: string;
  readonly name: string;
  readonly connectionName: string;
  showSearch = $state(false);
  status = $state<TerminalTabStatus>("connecting");
  ready = $state(false);
  readonly conn: Connection | undefined;
  readonly openedEnv: string;
  connectStartedAt = $state(Date.now());
  failure = $state.raw<ConnectFailure | null>(null);
  remoteTitle = $state<string | null>(null);
  lastCwd = $state<string | null>(null);
  commandBlockCount = $state(0);
  lastExitCode = $state<number | null>(null);
  triggerAlert = $state<string | null>(null);
  disconnectedUnexpectedly = $state(false);
  bell = $state(false);
  progress = $state<{ state: ProgressState; value: number } | null>(null);
  handoffContext = $state.raw<TerminalHandoffContext | null>(null);
  groupId = $state<string | null>(null);

  constructor(
    id: string,
    name: string,
    connectionName: string,
    status: TerminalTabStatus,
    conn?: Connection,
    openedEnv?: string,
  ) {
    this.id = id;
    this.name = name;
    this.connectionName = connectionName;
    this.status = status;
    this.conn = conn;
    this.openedEnv = openedEnv ?? sessionOpenedEnv(id) ?? getSessionActiveEnv();
    rememberSessionEnv(id, this.openedEnv);
  }

  get remoteCwd(): string | null {
    return this.lastCwd;
  }

  set remoteCwd(value: string | null) {
    this.lastCwd = value;
  }

  get term(): Terminal | undefined {
    return runtimes.get(this.id)?.term;
  }

  get searchAddon(): SearchAddon | undefined {
    return runtimes.get(this.id)?.searchAddon;
  }

  async ensureSearchAddon(): Promise<SearchAddon | undefined> {
    const rt = runtimes.get(this.id);
    if (!rt) return undefined;
    if (rt.searchAddon) return rt.searchAddon;
    const addon = await rt.ensureSearchAddon?.();
    if (addon) rt.searchAddon = addon;
    return addon;
  }
}

class TerminalStoreState {
  broadcastMode = $state<BroadcastMode>("off");
  /** Route change waiting for the user; renders `ConnectionChangeModal`. */
  pendingChange = $state<PendingChangePrompt | null>(null);
  /** Metadata only; replaced wholesale on add/remove. */
  tabs = $state.raw<TabState[]>([]);
  detachedSessions = $state<DetachedSession[]>([]);
  popoutSessions = $state<PopoutSession[]>([]);
  activeSessionCount = $state(0);
  activeTabId = $state<string | null>(null);
  /** Split layouts; each shows two or more tabs side by side. */
  splits = $state.raw<SplitNode[]>([]);

  /** Tabs whose terminal is on screen: the active tab's split, or the active tab alone. */
  shownIds: string[] = [];
  /** False while another view covers the Terminals panel. */
  terminalsVisible = false;
  /** Group of a session while it runs in the background or in its own window. */
  readonly awayGroups = new Map<string, string>();
  /** Per-tab cooldown for passive output trigger notifications (ms since epoch). */
  readonly lastTriggerNotifyAt = new Map<string, number>();
  /** Exit code of a finished session; arrives just before its `pty-exit`. */
  readonly exitCodes = new Map<string, number>();
  /** Closed-tab history for "Reopen closed tab", newest last. */
  readonly closedTabs: Connection[] = [];

  xtermMod: TerminalXtermModule | null = null;
  xtermModPromise: Promise<TerminalXtermModule> | null = null;
  shortcutHandler: ((id: string) => boolean) | null = null;
}

export const termStore = new TerminalStoreState();

export function loadXtermModule(): Promise<TerminalXtermModule> {
  if (termStore.xtermMod) return Promise.resolve(termStore.xtermMod);
  if (!termStore.xtermModPromise) {
    termStore.xtermModPromise = import("$lib/utils/terminal-xterm").then((m) => {
      termStore.xtermMod = m;
      return m;
    });
  }
  return termStore.xtermModPromise;
}

/** Strip CR/LF so handoff commands can never auto-execute on a remote shell. */
export function sanitizeNonExecutingCommand(raw: string): string {
  return raw.replace(/[\r\n]+/g, " ").trim();
}

/** Drop inventory-scoped terminal UI that must not survive a profile switch. */
export function resetTerminalInventoryForEnvSwitch(): void {
  termStore.closedTabs.length = 0;
  termStore.pendingChange = null;
}

export function findTab(tabId: string): TabState | undefined {
  return termStore.tabs.find((t) => t.id === tabId);
}

export function findDetachedSession(sessionId: string): DetachedSession | undefined {
  return termStore.detachedSessions.find((s) => s.id === sessionId);
}

export function splitOf(tabId: string | null): SplitNode | undefined {
  return tabId ? termStore.splits.find((root) => containsPane(root, tabId)) : undefined;
}

/** Take a tab out of its split; a split left with one pane dissolves. */
export function leaveSplit(tabId: string) {
  termStore.splits = termStore.splits.flatMap((root) => {
    if (!containsPane(root, tabId)) return [root];
    const rest = removePane(root, tabId);
    return rest?.kind === "split" ? [rest] : [];
  });
}

export function placeInSplit(tabId: string, targetTabId: string, side: SplitSide) {
  leaveSplit(tabId);
  const root = splitOf(targetTabId);
  const next = insertPane(root ?? { kind: "pane", tabId: targetTabId }, targetTabId, tabId, side);
  termStore.splits = root
    ? termStore.splits.map((r) => (r === root ? next : r))
    : [...termStore.splits, next];
}

export function revealShownTerminals() {
  for (const id of termStore.shownIds) {
    const rt = runtimes.get(id);
    if (!rt) continue;
    rt.session?.setVisible(true);
    flushRuntime(rt);
    scheduleFit(id);
  }
}

/** Show the terminals now on screen and release the renderers of the rest. */
export function updateShownTerminals() {
  const root = splitOf(termStore.activeTabId);
  const next = root ? paneIds(root) : termStore.activeTabId ? [termStore.activeTabId] : [];
  for (const id of termStore.shownIds) {
    if (!next.includes(id)) runtimes.get(id)?.session?.setVisible(false);
  }
  termStore.shownIds = next;
  if (termStore.terminalsVisible) revealShownTerminals();
}

export function flushPendingTabOutput(tab: Pick<TerminalTab, "id">) {
  const rt = runtimes.get(tab.id);
  if (rt) flushRuntime(rt);
}

export function setActiveTab(tabId: string | null) {
  if (termStore.activeTabId === tabId) return;

  termStore.activeTabId = tabId;
  updateShownTerminals();
  if (!tabId) {
    void setWindowProgress(0, 0);
    return;
  }

  const tab = findTab(tabId);
  if (tab) {
    tab.bell = false;
    if (tab.groupId) expandTabGroup(tab.groupId);
    if (tab.progress) {
      void setWindowProgress(tab.progress.state, tab.progress.value);
    } else {
      void setWindowProgress(0, 0);
    }
  }

  const rt = runtimes.get(tabId);
  if (rt?.term) {
    requestAnimationFrame(() => rt.term?.focus());
  }
}

/** Pause rendering output into xterm (and cursor blink) while the Terminals
 *  view is hidden; buffered output is flushed into the active tab on show. */
export function setTerminalsVisible(visible: boolean) {
  if (termStore.terminalsVisible === visible) return;
  termStore.terminalsVisible = visible;
  for (const rt of runtimes.values()) {
    setBlinkSuspended(rt, !visible);
    if (!visible) {
      rt.session?.setVisible(false);
    }
  }
  if (visible) revealShownTerminals();
}

export function cleanupTabUi(tabId: string) {
  disposeRuntime(tabId);
  const root = splitOf(tabId);
  const panes = root ? paneIds(root) : [];
  const at = panes.indexOf(tabId);
  const paneNeighbour = panes[at + 1] ?? panes[at - 1];
  leaveSplit(tabId);
  termStore.shownIds = termStore.shownIds.filter((id) => id !== tabId);
  if (findTab(tabId)) termStore.tabs = termStore.tabs.filter((t) => t.id !== tabId);

  if (termStore.activeTabId === tabId) {
    setActiveTab(paneNeighbour ?? (termStore.tabs.length > 0 ? termStore.tabs[0].id : null));
  } else {
    updateShownTerminals();
  }
}

/** Re-fit the active terminal — e.g. when switching back to the Terminals
 *  view. Hidden tabs are fitted when they become active. */
export function fitActiveTerminal() {
  for (const id of termStore.shownIds) scheduleFit(id);
}

/** Focus the active terminal tab's xterm instance. */
export function focusActiveTerminal() {
  if (!termStore.activeTabId) return;
  const term = runtimes.get(termStore.activeTabId)?.term;
  if (!term) return;
  term.focus();
  scheduleFit(termStore.activeTabId);
}

export function failConnect(tab: TabState, failure: ConnectFailure) {
  tab.failure = failure;
  tab.status = "error";
}

export async function sealSessionUi(sessionId: string): Promise<void> {
  try {
    await invoke("seal_session_ui", { sessionId });
  } catch {
    // Non-fatal if the backend session is already gone.
  }
}

export function removePopoutSession(sessionId: string) {
  termStore.popoutSessions = termStore.popoutSessions.filter((s) => s.id !== sessionId);
}

export async function syncPopoutSessions() {
  try {
    const remote = await invoke<
      Array<{
        session_id: string;
        connection_name: string;
        window_label: string;
      }>
    >("list_popout_sessions");
    termStore.popoutSessions = remote.map((session) => ({
      id: session.session_id,
      name: session.connection_name,
      connectionName: session.connection_name,
      windowLabel: session.window_label,
      openedEnv: sessionOpenedEnv(session.session_id) ?? getSessionActiveEnv(),
    }));
  } catch {
    // Non-fatal if backend is unavailable during startup.
  }
}

export function removeDetachedSession(sessionId: string) {
  termStore.detachedSessions = termStore.detachedSessions.filter((s) => s.id !== sessionId);
}

export async function syncDetachedSessions() {
  try {
    const remote = await invoke<Array<{ session_id: string; connection_name: string }>>(
      "list_detached_sessions",
    );
    termStore.detachedSessions = remote.map((session) => ({
      id: session.session_id,
      name: session.connection_name,
      connectionName: session.connection_name,
      openedEnv: sessionOpenedEnv(session.session_id) ?? getSessionActiveEnv(),
    }));
  } catch {
    // Non-fatal if backend is unavailable during startup.
  }
}

export async function syncActiveSessionCount() {
  try {
    termStore.activeSessionCount = await invoke<number>("count_active_sessions");
  } catch {
    termStore.activeSessionCount = termStore.tabs.length + termStore.detachedSessions.length;
  }
}
