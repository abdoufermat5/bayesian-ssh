import { tick } from "svelte";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { Terminal } from "@xterm/xterm";
import { notify } from "$lib/stores/notifications.svelte";
import type { SplitSide } from "$lib/utils/split-layout";
import { requestAttentionIfUnfocused, setWindowProgress } from "$lib/utils/window-signals";
import { buildTerminalOptions } from "$lib/utils/terminal-options";
import { stripTerminalControls } from "$lib/utils/connect-failure";
import { looksLikeInteractiveAuthPrompt, matchOutputTriggers } from "$lib/utils/terminal-safety";
import {
  createRuntime,
  flushRuntime,
  MAX_PENDING_OUTPUT_BYTES,
  remeasureFonts,
  runtimes,
  scheduleFit,
  setBlinkSuspended,
} from "$lib/stores/terminal-runtime";
import {
  getTerminalFontSize,
  updateTerminalFontSize,
} from "$lib/stores/terminal-appearance.svelte";
import { findGroup } from "$lib/stores/tab-groups.svelte";
import {
  cleanupTabUi,
  CONNECT_WINDOW_MS,
  findTab,
  loadXtermModule,
  placeInSplit,
  setActiveTab,
  TabState,
  termStore,
  TRIGGER_NOTIFY_COOLDOWN_MS,
  type ReattachSessionPayload,
} from "./state.svelte";
import {
  browseFilesForTab,
  copyLastCommand,
  copyLastOutput,
  getBroadcastTargetIds,
  navigateCommandBlock,
  routeTerminalInput,
  saveLastCommandAsSnippet,
  stopBroadcast,
  toggleTerminalSearch,
} from "./broadcast-blocks";

const OSC_SEQUENCE_RE = /\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)/g;
const RECENT_OUTPUT_MAX = 4096;

export function deliverPtyOutput(sessionId: string, data: string, bytes: number) {
  if (!data && bytes <= 0) return;
  const rt = runtimes.get(sessionId);
  if (!rt) {
    if (bytes > 0) {
      invoke("ack_pty", { sessionId, bytes }).catch(() => {});
    }
    return;
  }

  // ssh's first output (banner, password prompt, remote prompt) means it is
  // past connecting; keep raw tail during connect window (stripped lazily in describeConnectFailure).
  const tab = findTab(sessionId);
  if (tab?.status === "connecting") tab.status = "connected";
  if (tab && Date.now() - tab.connectStartedAt < CONNECT_WINDOW_MS) {
    rt.recentOutput =
      data.length >= RECENT_OUTPUT_MAX
        ? data.slice(-RECENT_OUTPUT_MAX)
        : (rt.recentOutput + data).slice(-RECENT_OUTPUT_MAX);
  }

  let stripped: string | null = null;
  const getStripped = () => (stripped ??= stripTerminalControls(data));

  // Bastion/Kerberos guardrail: if any pane receiving broadcast input displays
  // an interactive password/OTP/bastion prompt, pause broadcast immediately.
  if (
    termStore.broadcastMode !== "off" &&
    tab &&
    getBroadcastTargetIds().includes(sessionId) &&
    looksLikeInteractiveAuthPrompt(getStripped())
  ) {
    stopBroadcast(`Broadcast paused: auth or bastion prompt detected on ${tab.name}`);
  }

  const isShown = termStore.terminalsVisible && termStore.shownIds.includes(sessionId);

  // Passive output triggers and standalone BEL on background tabs (rate-limited).
  if (tab && !isShown) {
    // Fast-check for BEL before stripping OSC sequences (\x1b]...\x07).
    if (data.includes("\x07") && data.replace(OSC_SEQUENCE_RE, "").includes("\x07")) {
      tab.bell = true;
      void requestAttentionIfUnfocused();
    }
    const match = matchOutputTriggers(getStripped());
    if (match) {
      tab.triggerAlert = match.label;
      const nowMs = Date.now();
      const prevMs = termStore.lastTriggerNotifyAt.get(sessionId) ?? 0;
      if (nowMs - prevMs >= TRIGGER_NOTIFY_COOLDOWN_MS) {
        termStore.lastTriggerNotifyAt.set(sessionId, nowMs);
        notify(`${tab.name}: ${match.label}`, match.severity === "error" ? "error" : "info");
        void requestAttentionIfUnfocused();
      }
    }
  }

  if (rt.session && isShown) {
    if (rt.pending.length > 0) flushRuntime(rt);
    rt.session.write(data, bytes);
    return;
  }

  // Terminal still being created or hidden: buffer in memory until visible/mounted.
  rt.pending.push({ data, bytes });
  rt.pendingBytes += bytes;

  if (rt.pendingBytes > MAX_PENDING_OUTPUT_BYTES) {
    let dropCount = 0;
    let droppedBytes = 0;
    while (dropCount < rt.pending.length && rt.pendingBytes > MAX_PENDING_OUTPUT_BYTES) {
      const dropped = rt.pending[dropCount++];
      rt.pendingBytes -= dropped.bytes;
      if (dropped.bytes > 0) droppedBytes += dropped.bytes;
    }
    if (dropCount > 0) {
      rt.pending = rt.pending.slice(dropCount);
    }
    if (droppedBytes > 0) {
      invoke("ack_pty", { sessionId, bytes: droppedBytes }).catch(() => {});
    }
  }
}

async function openTerminalInstance(
  tabId: string,
  container: HTMLElement,
  options?: { banner?: string; replay?: string },
): Promise<Terminal | null> {
  const termOptions = buildTerminalOptions();
  const xterm = await loadXtermModule();
  await xterm.waitForTerminalFont(String(termOptions.fontFamily), remeasureFonts);

  const rt = runtimes.get(tabId);
  // Tab closed while the font was loading.
  if (!rt) return null;
  if (!container.isConnected) {
    cleanupTabUi(tabId);
    return null;
  }

  const tab = findTab(tabId);

  const session = xterm.createXtermSession(container, tabId, {
    terminalOptions: termOptions,
    getConnectionName: () => tab?.name ?? "terminal",
    onOpenSearch: () => {
      toggleTerminalSearch(tabId);
    },
    onShortcut: (id) => termStore.shortcutHandler?.(id) ?? false,
    onNavigateBlock: (direction) => navigateCommandBlock(tabId, direction),
    menuActions: {
      browseFilesHere: tab?.conn
        ? () => {
            browseFilesForTab(tabId);
          }
        : undefined,
      getCwd: () => tab?.lastCwd ?? null,
      hasCommandBlocks: () => {
        const currentRt = runtimes.get(tabId);
        if (!currentRt) return false;
        currentRt.blocks.pruneEvicted();
        return currentRt.blocks.size > 0;
      },
      copyLastCommand: () => {
        copyLastCommand(tabId);
      },
      copyLastOutput: () => {
        copyLastOutput(tabId);
      },
      saveLastCommandAsSnippet: () => {
        saveLastCommandAsSnippet(tabId);
      },
    },
    onZoom: (delta) => {
      updateTerminalFontSize(getTerminalFontSize() + delta);
    },
    onInput: (data) => {
      routeTerminalInput(tabId, data);
    },
    signals: {
      onTitle: (title) => {
        if (tab) {
          tab.remoteTitle = title ? title.trim() : null;
        }
      },
      onCwd: (cwd) => {
        if (tab) {
          tab.lastCwd = cwd;
        }
      },
      onOsc133: (event, pos) => {
        const currentRt = runtimes.get(tabId);
        const liveTerm = currentRt?.term;
        if (!currentRt || !liveTerm) return;
        if (liveTerm.buffer.active.type !== "normal") return;
        currentRt.blocks.handleOsc133(event, pos, Date.now(), () => liveTerm.registerMarker(0));
        currentRt.blocks.pruneEvicted();
        if (tab) tab.commandBlockCount = currentRt.blocks.size;
      },
      onCommandDone: (exitCode) => {
        if (!tab) return;
        tab.lastExitCode = exitCode;
        const isTabActive = termStore.shownIds.includes(tabId) && termStore.terminalsVisible;
        if (!isTabActive) {
          const codeText = exitCode === null ? "" : ` (exit ${exitCode})`;
          notify(
            `Command finished on ${tab.name}${codeText}`,
            exitCode && exitCode !== 0 ? "error" : "info",
          );
          void requestAttentionIfUnfocused();
        }
      },
      onBell: () => {
        const isTabActive = termStore.shownIds.includes(tabId) && termStore.terminalsVisible;
        getCurrentWindow()
          .isFocused()
          .then((isFocused) => {
            if (tab && (!isTabActive || !isFocused)) {
              tab.bell = true;
            }
          })
          .catch(() => {
            if (tab && (!isTabActive || !document.hasFocus())) {
              tab.bell = true;
            }
          });
        void requestAttentionIfUnfocused();
      },
      onProgress: (state, value) => {
        if (tab) {
          tab.progress = state === 0 ? null : { state, value };
          if (tabId === termStore.activeTabId) {
            void setWindowProgress(state, value);
          }
        }
      },
    },
  });

  rt.session = session;
  rt.term = session.term;
  rt.fitAddon = session.fitAddon;
  rt.ensureSearchAddon = session.ensureSearchAddon;

  const isVisible = termStore.shownIds.includes(tabId) && termStore.terminalsVisible;
  session.setVisible(isVisible);

  if (!termStore.terminalsVisible) setBlinkSuspended(rt, true);

  // Order matters: replay (older buffered history) first, then any live
  // output that arrived while this terminal was being created (reattach
  // race), then the banner.
  if (options?.replay) {
    xterm.safeWrite(session.term, options.replay, () => {
      session.term.scrollToBottom();
      invoke("redraw_pty", { sessionId: tabId }).catch(() => {});
    });
  }

  if (rt.pending.length > 0 && isVisible) flushRuntime(rt);

  if (options?.banner && !options?.replay) {
    xterm.safeWrite(session.term, `${options.banner}\r\n`, () => {
      session.term.scrollToBottom();
    });
  }

  if (tab) tab.ready = true;

  requestAnimationFrame(() => {
    scheduleFit(tabId);
    session.term.focus();
  });

  return session.term;
}

async function waitForTerminalContainer(tabId: string): Promise<HTMLElement | null> {
  for (let attempt = 0; attempt < 20; attempt += 1) {
    const container = document.getElementById(`terminal-${tabId}`);
    if (container) return container;
    await tick();
  }
  // If TerminalsView is lazy-loading its chunk on first connect, wait across frames.
  for (let frame = 0; frame < 90; frame += 1) {
    await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
    const container = document.getElementById(`terminal-${tabId}`);
    if (container) return container;
  }
  return null;
}

/** New tabs go after the last tab of their group, or at the end. */
function withTabPlaced(tab: TabState): TabState[] {
  let at = termStore.tabs.length;
  if (tab.groupId) {
    termStore.tabs.forEach((t, i) => {
      if (t.groupId === tab.groupId) at = i + 1;
    });
  }
  return [...termStore.tabs.slice(0, at), tab, ...termStore.tabs.slice(at)];
}

export async function mountTerminalTab(
  tab: TabState,
  options?: { banner?: string; replay?: string; split?: { targetId: string; side: SplitSide } },
): Promise<Terminal | null> {
  // The runtime exists before the xterm instance so output arriving during
  // creation is buffered rather than dropped.
  createRuntime(tab.id);
  termStore.tabs = withTabPlaced(tab);
  if (options?.split && findTab(options.split.targetId)) {
    placeInSplit(tab.id, options.split.targetId, options.split.side);
  }
  setActiveTab(tab.id);

  const container = await waitForTerminalContainer(tab.id);
  if (!container) {
    cleanupTabUi(tab.id);
    throw new Error("Terminal view is not ready. Try again.");
  }

  return openTerminalInstance(tab.id, container, options);
}

export async function mountReattachedSession(info: ReattachSessionPayload): Promise<void> {
  if (findTab(info.session_id)) {
    setActiveTab(info.session_id);
    return;
  }

  const tab = new TabState(
    info.session_id,
    info.connection_name,
    info.connection_name,
    "connected",
  );
  const groupId = termStore.awayGroups.get(info.session_id);
  termStore.awayGroups.delete(info.session_id);
  if (findGroup(groupId ?? null)) tab.groupId = groupId!;
  const term = await mountTerminalTab(tab, { replay: info.buffered_output });
  if (!term) return;

  // The PTY kept the size of its previous view; align it with this one once
  // the new terminal has been fitted.
  requestAnimationFrame(() => {
    requestAnimationFrame(() => {
      termStore.xtermMod?.syncPtySize(tab.id, term);
      term.scrollToBottom();
      invoke("redraw_pty", { sessionId: tab.id }).catch(() => {});
    });
  });
}
