import type { Terminal } from "@xterm/xterm";

export interface OutputCoalescer {
  /** Queue PTY output; it is written to the terminal on the next animation frame. */
  push: (data: string, bytes?: number) => void;
  /** Immediately write everything queued so far (e.g. before a scroll). */
  flush: () => void;
  /** Stop the flush timer and drop any queued output. */
  dispose: () => void;
}

const MAX_WRITE_CHUNK = 64 * 1024;
const MAX_QUEUE_BYTES = 2 * 1024 * 1024;

/**
 * Coalesce PTY output events into a single FIFO-serialized `term.write` per
 * animation frame, keeping chunk ordering and UTF-16 surrogate pairs intact.
 */
export function createOutputCoalescer(
  term: Terminal,
  options?: { onFlush?: () => void; onAck?: (bytes: number) => void },
): OutputCoalescer {
  let pending = "";
  let pendingBytes = 0;
  let rafId: number | null = null;
  let disposed = false;

  const isTermAlive = () => {
    try {
      return !(term as Terminal & { isDisposed?: boolean }).isDisposed;
    } catch {
      return false;
    }
  };

  const writeQueue: Array<{ data: string; bytes: number }> = [];
  let writing = false;

  const ackRemaining = () => {
    for (const rest of writeQueue.splice(0)) {
      if (rest.bytes > 0) options?.onAck?.(rest.bytes);
    }
  };

  const drainWriteQueue = () => {
    if (writing) return;
    const next = writeQueue.shift();
    if (!next) return;
    if (disposed || !isTermAlive()) {
      if (next.bytes > 0) options?.onAck?.(next.bytes);
      ackRemaining();
      return;
    }
    writing = true;
    const finishItem = () => {
      writing = false;
      options?.onFlush?.();
      if (next.bytes > 0) options?.onAck?.(next.bytes);
      drainWriteQueue();
    };
    const { data } = next;
    if (data.length <= MAX_WRITE_CHUNK) {
      try {
        term.write(data, finishItem);
      } catch {
        finishItem();
      }
      return;
    }
    let offset = 0;
    const writeNext = () => {
      if (disposed || !isTermAlive()) {
        writing = false;
        if (next.bytes > 0) options?.onAck?.(next.bytes);
        ackRemaining();
        return;
      }
      if (offset >= data.length) {
        finishItem();
        return;
      }
      let end = Math.min(offset + MAX_WRITE_CHUNK, data.length);
      // Avoid bisecting a UTF-16 surrogate pair at the chunk boundary.
      if (end < data.length) {
        const lastCode = data.charCodeAt(end - 1);
        if (lastCode >= 0xd800 && lastCode <= 0xdbff) {
          end -= 1;
        }
      }
      const chunk = data.slice(offset, end);
      offset = end;
      try {
        term.write(chunk, writeNext);
      } catch {
        finishItem();
      }
    };
    writeNext();
  };

  const flush = () => {
    if (rafId !== null) {
      cancelAnimationFrame(rafId);
      rafId = null;
    }
    if (disposed || (!pending && pendingBytes === 0)) return;
    const data = pending;
    const bytes = pendingBytes;
    pending = "";
    pendingBytes = 0;
    writeQueue.push({ data, bytes });
    drainWriteQueue();
  };

  return {
    push(data: string, bytes = 0) {
      if (disposed || (!data && bytes <= 0)) {
        if (disposed && bytes > 0) options?.onAck?.(bytes);
        return;
      }
      pending += data;
      pendingBytes += bytes;
      // If queue is dangerously large, flush immediately to prevent OOM.
      if (pending.length >= MAX_QUEUE_BYTES) {
        flush();
        return;
      }
      if (rafId === null) {
        rafId = requestAnimationFrame(() => {
          rafId = null;
          flush();
        });
      }
    },
    flush,
    dispose() {
      disposed = true;
      if (pendingBytes > 0) {
        options?.onAck?.(pendingBytes);
      }
      pending = "";
      pendingBytes = 0;
      ackRemaining();
      if (rafId !== null) {
        cancelAnimationFrame(rafId);
        rafId = null;
      }
    },
  };
}
