import type { Terminal } from "@xterm/xterm";
import { ProgressAddon } from "@xterm/addon-progress";
import type { ProgressState } from "$lib/utils/window-signals";
import { parseOsc133, parseOsc7Cwd, type Osc133Event } from "$lib/utils/terminal-safety";
export {
  requestAttentionIfUnfocused,
  setWindowProgress,
  type ProgressState,
} from "$lib/utils/window-signals";

export interface TerminalSignalHandlers {
  onTitle(title: string): void;
  onBell(): void;
  onProgress(state: ProgressState, value: number): void; // value 0-100
  onCwd?(cwd: string): void;
  onCommandDone?(exitCode: number | null): void;
  onOsc133?(event: Osc133Event, position: { row: number; col: number }): void;
}

/**
 * Loads @xterm/addon-progress and wires term.onTitleChange / term.onBell /
 * progress.onChange, plus passive OSC 7 (remote CWD) and OSC 133 (shell
 * integration command completion) handlers. Returns cleanup disposing all.
 */
export function attachXtermSignals(term: Terminal, handlers: TerminalSignalHandlers): () => void {
  const progressAddon = new ProgressAddon();
  term.loadAddon(progressAddon);

  const dTitle = term.onTitleChange((title: string) => {
    handlers.onTitle(title);
  });

  const dBell = term.onBell(() => {
    handlers.onBell();
  });

  const dProgress = progressAddon.onChange((event) => {
    handlers.onProgress(event.state, event.value);
  });

  const dOsc7 = term.parser.registerOscHandler(7, (data) => {
    const cwd = parseOsc7Cwd(data);
    if (cwd) handlers.onCwd?.(cwd);
    return true;
  });

  const dOsc133 = term.parser.registerOscHandler(133, (data) => {
    const ev = parseOsc133(data);
    if (ev) {
      const buf = term.buffer.active;
      handlers.onOsc133?.(ev, { row: buf.baseY + buf.cursorY, col: buf.cursorX });
      if (ev.kind === "command-done") {
        handlers.onCommandDone?.(ev.exitCode);
      }
    }
    return true;
  });

  return () => {
    for (const d of [dTitle, dBell, dProgress, dOsc7, dOsc133, progressAddon]) {
      try {
        d.dispose();
      } catch {}
    }
  };
}
