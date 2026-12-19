import type { SplitNode } from "$lib/utils/split-layout";
import type { TabGroup } from "$lib/utils/tab-groups";
import { getTabGroups } from "$lib/stores/tab-groups.svelte";
import {
  findTab,
  setActiveTab,
  splitOf,
  termStore,
  type BroadcastMode,
  type TerminalTab,
} from "./terminal/state.svelte";
import { getBroadcastTargetIds } from "./terminal/broadcast-blocks";

export type {
  BroadcastMode,
  ConnectOptions,
  DetachedSession,
  PendingChangePrompt,
  PopoutSession,
  TerminalHandoffContext,
  TerminalTab,
  TerminalTabStatus,
} from "./terminal/state.svelte";

export {
  fitActiveTerminal,
  flushPendingTabOutput,
  focusActiveTerminal,
  resetTerminalInventoryForEnvSwitch,
  sanitizeNonExecutingCommand,
  setActiveTab,
  setTerminalsVisible,
} from "./terminal/state.svelte";

export {
  browseFilesForTab,
  closeTerminalSearch,
  copyLastCommand,
  copyLastOutput,
  dismissTabHandoffContext,
  dismissTriggerAlert,
  getBroadcastTargetIds,
  getTabCommandBlocks,
  insertTabCommandWithoutExecute,
  navigateCommandBlock,
  saveLastCommandAsSnippet,
  setBroadcastMode,
  setTabHandoffContext,
  stopBroadcast,
  toggleTerminalSearch,
  writeToActiveTerminal,
} from "./terminal/broadcast-blocks";

export {
  acceptPendingChange,
  cancelConnect,
  closeAllTabs,
  connectSSH,
  detachTab,
  disconnectTab,
  dismissPendingChange,
  dockPopoutSession,
  focusPopoutSession,
  popOutDetachedSession,
  popOutTab,
  reattachSession,
  reopenClosedTab,
  retryConnect,
  runTerminalShortcut,
  terminateAllDetachedSessions,
  terminateDetachedSession,
  terminatePopoutSession,
} from "./terminal/sessions";

export {
  addTabToGroup,
  applyWorkspaceSplits,
  closeTabGroup,
  createTabGroup,
  moveTab,
  openTabGroup,
  removeTabFromGroup,
  resizeSplit,
  splitTab,
  toggleTabGroupCollapsed,
  ungroupTabGroup,
  unsplitTab,
} from "./terminal/panes-groups";

export { initTerminalListeners, teardownTerminalListeners } from "./terminal/listeners";

export function getTerminalState() {
  return {
    get tabs(): readonly TerminalTab[] {
      return termStore.tabs;
    },
    get detachedSessions() {
      return termStore.detachedSessions;
    },
    get popoutSessions() {
      return termStore.popoutSessions;
    },
    get activeTabId() {
      return termStore.activeTabId;
    },
    /** Tab groups, open or remembered, in creation order. */
    get groups(): readonly TabGroup[] {
      return getTabGroups();
    },
    /** Split holding the active tab, when it is shown beside others. */
    get activeSplit(): SplitNode | undefined {
      return splitOf(termStore.activeTabId);
    },
    /** Every split layout, including those of tabs not in view. */
    get splits(): readonly SplitNode[] {
      return termStore.splits;
    },
    /** Metadata of the active tab, if any. */
    get activeTab(): TerminalTab | undefined {
      return termStore.activeTabId ? findTab(termStore.activeTabId) : undefined;
    },
    set activeTabId(value: string | null) {
      setActiveTab(value);
    },
    get count() {
      return termStore.tabs.length;
    },
    get pendingChange() {
      return termStore.pendingChange;
    },
    get detachedCount() {
      return termStore.detachedSessions.length;
    },
    get popoutCount() {
      return termStore.popoutSessions.length;
    },
    get externalSessionCount() {
      return termStore.detachedSessions.length + termStore.popoutSessions.length;
    },
    get totalSessionCount() {
      return termStore.activeSessionCount;
    },
    get broadcastMode(): BroadcastMode {
      return termStore.broadcastMode;
    },
    get broadcastTargetIds(): string[] {
      return getBroadcastTargetIds();
    },
  };
}
