import type { Terminal } from "@xterm/xterm";
import type { SerializeAddon } from "@xterm/addon-serialize";

const addonMap = new WeakMap<Terminal, SerializeAddon>();

/**
 * Lazy-load SerializeAddon on demand (only when snapshotting for detach/popout/dock)
 * and serialize full state incl. modes and alt buffer (scrollback capped to the
 * terminal's scrollback option). Never throws.
 */
export async function snapshotTerminal(term: Terminal): Promise<string | null> {
  try {
    if (!term || (term as Terminal & { isDisposed?: boolean }).isDisposed) return null;
    let addon = addonMap.get(term);
    if (!addon) {
      const { SerializeAddon } = await import("@xterm/addon-serialize");
      if ((term as Terminal & { isDisposed?: boolean }).isDisposed) return null;
      addon = new SerializeAddon();
      term.loadAddon(addon);
      addonMap.set(term, addon);
    }
    return addon.serialize({
      scrollback: term.options?.scrollback,
      excludeModes: false,
      excludeAltBuffer: false,
    });
  } catch (err) {
    console.error("Failed to snapshot terminal", err);
    return null;
  }
}
