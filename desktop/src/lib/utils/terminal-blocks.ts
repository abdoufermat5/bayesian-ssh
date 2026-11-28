import type { IBuffer, IMarker, Terminal } from "@xterm/xterm";
import type { Osc133Event } from "./terminal-safety";

/** Hard cap on tracked OSC 133 command blocks per terminal pane. */
export const MAX_COMMAND_BLOCKS = 100;

/** Custom window event dispatched when saving a terminal command as a snippet. */
export const SNIPPET_PREFILL_EVENT = "bssh:prefill-snippet";

export interface SnippetPrefillDetail {
  body: string;
}

/** Dispatch the snippet prefill event so the Snippets drawer / modal can open pre-populated. */
export function dispatchPrefillSnippet(body: string): void {
  if (typeof window === "undefined") return;
  window.dispatchEvent(
    new CustomEvent<SnippetPrefillDetail>(SNIPPET_PREFILL_EVENT, {
      detail: { body },
    }),
  );
}

/**
 * Lightweight pointer to an OSC 133 command block inside an xterm buffer.
 * Stores row/column coordinates only — never duplicates command or output text.
 */
export interface CommandBlock {
  readonly id: number;
  promptRow: number;
  commandRow: number;
  commandCol: number;
  outputRow: number | null;
  outputCol: number | null;
  endRow: number | null;
  endCol: number | null;
  exitCode: number | null;
  startedAt: number;
  durationMs: number | null;
}

export interface BufferPosition {
  row: number;
  col: number;
}

interface InternalBlock {
  data: CommandBlock;
  promptMarker?: IMarker;
  commandMarker?: IMarker;
  outputMarker?: IMarker;
  endMarker?: IMarker;
  committed: boolean;
}

function disposeBlockMarkers(entry: InternalBlock): void {
  for (const marker of [entry.promptMarker, entry.commandMarker, entry.outputMarker, entry.endMarker]) {
    if (marker && !marker.isDisposed) {
      try {
        marker.dispose();
      } catch {
        // Marker may already be disposed by xterm.
      }
    }
  }
  entry.promptMarker = undefined;
  entry.commandMarker = undefined;
  entry.outputMarker = undefined;
  entry.endMarker = undefined;
}

function syncBlockFromMarkers(entry: InternalBlock): boolean {
  if (entry.promptMarker) {
    if (entry.promptMarker.isDisposed || entry.promptMarker.line < 0) return false;
    entry.data.promptRow = entry.promptMarker.line;
  }
  if (entry.commandMarker) {
    if (entry.commandMarker.isDisposed || entry.commandMarker.line < 0) return false;
    entry.data.commandRow = entry.commandMarker.line;
  }
  if (entry.outputMarker) {
    if (entry.outputMarker.isDisposed || entry.outputMarker.line < 0) return false;
    entry.data.outputRow = entry.outputMarker.line;
  }
  if (entry.endMarker) {
    if (entry.endMarker.isDisposed || entry.endMarker.line < 0) return false;
    entry.data.endRow = entry.endMarker.line;
  }
  return true;
}

/**
 * Pure scrollback-eviction helper: prunes command blocks whose starting rows
 * fell below `minValidRow` (e.g. `buffer.baseY` or the oldest retained buffer row).
 */
export function pruneEvictedBlocks<
  T extends Pick<CommandBlock, "promptRow" | "commandRow" | "outputRow" | "endRow">,
>(blocks: readonly T[], minValidRow: number): T[] {
  if (minValidRow <= 0) {
    return blocks.filter((b) => b.promptRow >= 0 && b.commandRow >= 0);
  }
  return blocks.filter((b) => b.promptRow >= minValidRow && b.commandRow >= minValidRow);
}

/**
 * Bounded per-pane ring buffer of OSC 133 command-block row pointers.
 */
export class CommandBlockBuffer {
  private readonly maxBlocks: number;
  private entries: InternalBlock[] = [];
  private active: InternalBlock | null = null;
  private nextId = 1;
  private navIndex: number | null = null;

  constructor(maxBlocks = MAX_COMMAND_BLOCKS) {
    this.maxBlocks = Math.max(1, maxBlocks);
  }

  get size(): number {
    return this.entries.length;
  }

  get navigationIndex(): number | null {
    return this.navIndex;
  }

  private commit(entry: InternalBlock): void {
    if (entry.committed) return;
    entry.committed = true;
    this.entries.push(entry);
    while (this.entries.length > this.maxBlocks) {
      const evicted = this.entries.shift();
      if (evicted) disposeBlockMarkers(evicted);
      if (this.navIndex !== null) {
        this.navIndex = this.navIndex > 0 ? this.navIndex - 1 : 0;
      }
    }
  }

  handleOsc133(
    event: Osc133Event,
    pos: BufferPosition,
    now = Date.now(),
    registerMarker?: () => IMarker | undefined,
  ): void {
    const safeMarker = (): IMarker | undefined => {
      if (!registerMarker) return undefined;
      try {
        const m = registerMarker();
        return m && !m.isDisposed && m.line >= 0 ? m : undefined;
      } catch {
        return undefined;
      }
    };

    switch (event.kind) {
      case "prompt-start": {
        if (this.active && !this.active.committed) {
          disposeBlockMarkers(this.active);
        }
        const marker = safeMarker();
        this.active = {
          data: {
            id: this.nextId++,
            promptRow: marker ? marker.line : pos.row,
            commandRow: marker ? marker.line : pos.row,
            commandCol: pos.col,
            outputRow: null,
            outputCol: null,
            endRow: null,
            endCol: null,
            exitCode: null,
            startedAt: now,
            durationMs: null,
          },
          promptMarker: marker,
          committed: false,
        };
        break;
      }
      case "command-start": {
        const marker = safeMarker();
        if (!this.active) {
          this.active = {
            data: {
              id: this.nextId++,
              promptRow: marker ? marker.line : pos.row,
              commandRow: marker ? marker.line : pos.row,
              commandCol: pos.col,
              outputRow: null,
              outputCol: null,
              endRow: null,
              endCol: null,
              exitCode: null,
              startedAt: now,
              durationMs: null,
            },
            promptMarker: marker,
            commandMarker: marker,
            committed: false,
          };
        } else {
          if (this.active.commandMarker && this.active.commandMarker !== this.active.promptMarker) {
            this.active.commandMarker.dispose();
          }
          this.active.commandMarker = marker;
          this.active.data.commandRow = marker ? marker.line : pos.row;
          this.active.data.commandCol = pos.col;
          this.active.data.startedAt = now;
        }
        break;
      }
      case "output-start": {
        const marker = safeMarker();
        if (!this.active) {
          this.active = {
            data: {
              id: this.nextId++,
              promptRow: marker ? marker.line : pos.row,
              commandRow: marker ? marker.line : pos.row,
              commandCol: 0,
              outputRow: marker ? marker.line : pos.row,
              outputCol: pos.col,
              endRow: null,
              endCol: null,
              exitCode: null,
              startedAt: now,
              durationMs: null,
            },
            outputMarker: marker,
            committed: false,
          };
        } else {
          this.active.outputMarker = marker;
          this.active.data.outputRow = marker ? marker.line : pos.row;
          this.active.data.outputCol = pos.col;
          this.active.data.startedAt = now;
        }
        this.commit(this.active);
        this.navIndex = null;
        break;
      }
      case "command-done": {
        const marker = safeMarker();
        if (this.active) {
          this.active.endMarker = marker;
          this.active.data.endRow = marker ? marker.line : pos.row;
          this.active.data.endCol = pos.col;
          this.active.data.exitCode = event.exitCode;
          this.active.data.durationMs = Math.max(0, now - this.active.data.startedAt);
          if (!this.active.committed) {
            this.commit(this.active);
          }
          this.active = null;
        } else if (this.entries.length > 0) {
          const last = this.entries[this.entries.length - 1];
          if (last.data.endRow === null) {
            last.endMarker = marker;
            last.data.endRow = marker ? marker.line : pos.row;
            last.data.endCol = pos.col;
            last.data.exitCode = event.exitCode;
            last.data.durationMs = Math.max(0, now - last.data.startedAt);
          }
        }
        break;
      }
    }
  }

  /**
   * Sync marker positions (when attached to xterm) and prune blocks evicted from
   * scrollback or whose rows fell below `minValidRow`.
   */
  pruneEvicted(minValidRow?: number): number {
    const before = this.entries.length;
    const kept: InternalBlock[] = [];

    for (const entry of this.entries) {
      const markerAlive = syncBlockFromMarkers(entry);
      const rowValid =
        markerAlive &&
        entry.data.promptRow >= 0 &&
        entry.data.commandRow >= 0 &&
        (minValidRow === undefined ||
          (entry.data.promptRow >= minValidRow && entry.data.commandRow >= minValidRow));
      if (rowValid) {
        kept.push(entry);
      } else {
        disposeBlockMarkers(entry);
      }
    }

    if (this.active && !this.active.committed) {
      const activeAlive = syncBlockFromMarkers(this.active);
      const activeRowValid =
        activeAlive &&
        (minValidRow === undefined ||
          (this.active.data.promptRow >= minValidRow && this.active.data.commandRow >= minValidRow));
      if (!activeRowValid) {
        disposeBlockMarkers(this.active);
        this.active = null;
      }
    }

    const removed = before - kept.length;
    this.entries = kept;
    if (removed > 0 && this.navIndex !== null) {
      this.navIndex = kept.length === 0 ? null : Math.max(0, Math.min(this.navIndex - removed, kept.length - 1));
    }
    return removed;
  }

  getBlocks(): CommandBlock[] {
    this.pruneEvicted();
    return this.entries.map((e) => ({ ...e.data }));
  }

  getLatest(): CommandBlock | null {
    this.pruneEvicted();
    const last = this.entries[this.entries.length - 1];
    return last ? { ...last.data } : null;
  }

  /**
   * Step through tracked command blocks (`Alt+Up` / `Alt+Down`).
   * Returns the target block to scroll to, or `null` when stepping down past
   * the newest block (signaling the caller to scroll to bottom) or when empty.
   */
  navigate(direction: "up" | "down"): { block: CommandBlock | null; moved: boolean } {
    this.pruneEvicted();
    const count = this.entries.length;
    if (count === 0) return { block: null, moved: false };

    if (direction === "up") {
      if (this.navIndex === null) {
        this.navIndex = count - 1;
      } else {
        this.navIndex = Math.max(0, this.navIndex - 1);
      }
      return { block: { ...this.entries[this.navIndex].data }, moved: true };
    }

    // direction === "down"
    if (this.navIndex === null) {
      return { block: null, moved: false };
    }
    if (this.navIndex >= count - 1) {
      this.navIndex = null;
      return { block: null, moved: true };
    }
    this.navIndex += 1;
    return { block: { ...this.entries[this.navIndex].data }, moved: true };
  }

  resetNavigation(): void {
    this.navIndex = null;
  }

  clear(): void {
    for (const entry of this.entries) disposeBlockMarkers(entry);
    if (this.active && !this.active.committed) disposeBlockMarkers(this.active);
    this.entries = [];
    this.active = null;
    this.navIndex = null;
  }

  dispose(): void {
    this.clear();
  }
}

/**
 * Join buffer rows `[startRow .. endRow]` (inclusive), honoring soft-wrapped lines
 * (`line.isWrapped`) so wrapped lines do not gain spurious newlines.
 */
function readBufferRange(
  buffer: Pick<IBuffer, "length" | "getLine">,
  startRow: number,
  endRow: number,
  startCol = 0,
  endCol?: number,
): string {
  if (startRow < 0 || startRow >= buffer.length || endRow < startRow) return "";
  const clampedEnd = Math.min(endRow, buffer.length - 1);
  const parts: string[] = [];

  for (let row = startRow; row <= clampedEnd; row++) {
    const line = buffer.getLine(row);
    if (!line) continue;
    const nextLine = row < clampedEnd ? buffer.getLine(row + 1) : undefined;
    const nextIsWrapped = Boolean(nextLine?.isWrapped);
    const fromCol = row === startRow ? Math.max(0, startCol) : 0;
    const toCol = row === clampedEnd && endCol !== undefined ? Math.max(fromCol, endCol) : undefined;
    // Preserve trailing spaces on rows whose continuation wraps onto the next row.
    const text = line.translateToString(!nextIsWrapped, fromCol, toCol);
    if (row > startRow && line.isWrapped && parts.length > 0) {
      parts[parts.length - 1] += text;
    } else {
      parts.push(text);
    }
  }

  return parts.join("\n");
}

/**
 * Extract the command string for `block` directly from `term.buffer.active`.
 */
export function readBlockCommand(
  term: { buffer: { active: Pick<IBuffer, "length" | "baseY" | "cursorY" | "getLine"> } },
  block: CommandBlock,
): string {
  const buffer = term.buffer.active;
  if (block.commandRow < 0 || block.commandRow >= buffer.length) return "";

  const startRow = block.commandRow;
  const startCol = Math.max(0, block.commandCol ?? 0);

  if (block.outputRow !== null) {
    if (block.outputRow === startRow) {
      return readBufferRange(buffer, startRow, startRow, startCol, block.outputCol ?? undefined).trim();
    }
    if (block.outputRow > startRow) {
      return readBufferRange(buffer, startRow, block.outputRow - 1, startCol).trim();
    }
  }

  const fallbackEnd = block.endRow !== null ? Math.max(startRow, block.endRow - 1) : startRow;
  return readBufferRange(buffer, startRow, fallbackEnd, startCol).trim();
}

/**
 * Extract the output text for `block` directly from `term.buffer.active`.
 */
export function readBlockOutput(
  term: { buffer: { active: Pick<IBuffer, "length" | "baseY" | "cursorY" | "getLine"> } },
  block: CommandBlock,
): string {
  const buffer = term.buffer.active;
  if (block.outputRow === null || block.outputRow < 0 || block.outputRow >= buffer.length) {
    return "";
  }

  const endRow = block.endRow ?? buffer.baseY + buffer.cursorY;
  const endCol = block.endRow !== null ? (block.endCol ?? 0) : undefined;

  let startRow = block.outputRow;
  let startCol = block.outputCol ?? 0;

  // If `133;C` fired on the same row as the command right before `\r\n`, skip the
  // command prefix on `outputRow` and begin reading after `outputCol`.
  if (startRow === block.commandRow && startCol > 0) {
    const line = buffer.getLine(startRow);
    const tail = line ? line.translateToString(true, startCol) : "";
    if (!tail) {
      startRow += 1;
      startCol = 0;
    }
  }

  if (endRow < startRow) return "";

  // When `133;D` fires at column 0 of `endRow`, output ended on `endRow - 1`.
  let lastRow = endRow;
  let lastCol = endCol;
  if (block.endRow !== null && (block.endCol ?? 0) === 0) {
    lastRow = endRow - 1;
    lastCol = undefined;
  }

  if (lastRow < startRow) return "";

  const raw = readBufferRange(buffer, startRow, lastRow, startCol, lastCol);
  return raw.replace(/\n+$/, "");
}
