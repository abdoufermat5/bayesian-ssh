import { invoke } from "@tauri-apps/api/core";
import type { Terminal } from "@xterm/xterm";
import type { FitAddon } from "@xterm/addon-fit";
import type { SearchAddon } from "@xterm/addon-search";
import { getTerminalSettings } from "$lib/utils/terminal-options";
import type { XtermSessionHandle } from "$lib/utils/terminal-xterm";
import { CommandBlockBuffer } from "$lib/utils/terminal-blocks";

/** Non-reactive per-tab runtime: xterm objects, buffers and cleanups. */
export interface TabRuntime {
  session?: XtermSessionHandle;
  term?: Terminal;
  fitAddon?: FitAddon;
  searchAddon?: SearchAddon;
  ensureSearchAddon?: () => Promise<SearchAddon | undefined>;
  /** Bounded OSC 133 command-block row-pointer ring buffer. */
  blocks: CommandBlockBuffer;
  /** Output received while the tab is hidden or still being created. */
  pending: Array<{ data: string; bytes: number }>;
  pendingBytes: number;
  /** Cursor blink turned off while the Terminals view is hidden. */
  blinkSuspended: boolean;
  /** Plain-text tail of ssh's output, kept to explain a failed connect. */
  recentOutput: string;
}

export const runtimes = new Map<string, TabRuntime>();

/** Cap on output buffered for a hidden tab before it is handed to xterm. */
export const MAX_PENDING_OUTPUT_BYTES = 256 * 1024;

export function flushRuntime(rt: TabRuntime) {
  if (!rt.session || rt.pending.length === 0) return;
  const chunks = rt.pending;
  rt.pending = [];
  rt.pendingBytes = 0;
  for (const chunk of chunks) {
    rt.session.write(chunk.data, chunk.bytes);
  }
}

export function createRuntime(tabId: string): TabRuntime {
  const existing = runtimes.get(tabId);
  if (existing) return existing;
  const rt: TabRuntime = {
    blocks: new CommandBlockBuffer(),
    pending: [],
    pendingBytes: 0,
    blinkSuspended: false,
    recentOutput: "",
  };
  runtimes.set(tabId, rt);
  return rt;
}

export function disposeRuntime(tabId: string) {
  const rt = runtimes.get(tabId);
  if (!rt) return;
  runtimes.delete(tabId);
  if (rt.pendingBytes > 0) {
    invoke("ack_pty", { sessionId: tabId, bytes: rt.pendingBytes }).catch(() => {});
  }
  rt.pending = [];
  rt.pendingBytes = 0;
  rt.blocks.dispose();
  rt.session?.dispose();
}

export function isContainerVisible(container: HTMLElement | null | undefined): boolean {
  if (!container) return false;
  // display:none (hidden tab/view) or detached from the document → skip.
  return container.isConnected && container.offsetParent !== null;
}

/**
 * Fit a tab's terminal at most once per animation frame via the session's single
 * coalesced RAF handle (shared with ResizeObserver).
 */
export function scheduleFit(tabId: string) {
  runtimes.get(tabId)?.session?.scheduleFit();
}

export function desiredCursorBlink(): boolean {
  return getTerminalSettings()?.terminal_cursor_blink ?? true;
}

export function setBlinkSuspended(rt: TabRuntime, suspend: boolean) {
  const term = rt.term;
  if (!term) return;
  if (suspend) {
    if (!rt.blinkSuspended && term.options.cursorBlink) {
      term.options.cursorBlink = false;
      rt.blinkSuspended = true;
    }
  } else if (rt.blinkSuspended) {
    term.options.cursorBlink = desiredCursorBlink();
    rt.blinkSuspended = false;
  }
}

/** Re-measure open terminals when the font finished loading after timeout. */
export function remeasureFonts() {
  for (const [id, rt] of runtimes) {
    const term = rt.term;
    if (!term) continue;
    const family = term.options.fontFamily;
    term.options.fontFamily = "monospace";
    term.options.fontFamily = family;
    scheduleFit(id);
  }
}
