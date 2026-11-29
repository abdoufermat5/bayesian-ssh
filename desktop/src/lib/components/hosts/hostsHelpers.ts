import type { Connection } from "$lib/types";
import { HOST_SHORTCUTS, IS_MAC, MOD, type Combo } from "$lib/shortcuts";
import type { HostSessionState } from "$lib/utils/host-sessions";

export type SortKey = "bayesian" | "name" | "recent" | "host";

export interface HostRow {
  conn: Connection;
  originalIndex: number;
}

export const SORT_OPTIONS = [
  { value: "bayesian", label: "Smart rank", description: "Frequency and recency" },
  { value: "recent", label: "Last used" },
  { value: "name", label: "Name" },
  { value: "host", label: "Address" },
];

/** Spoken text and tooltip of a row's session lamp, e.g. "2 live sessions". */
export function sessionLabel(session: HostSessionState): string {
  if (session.count === 0) return "No open sessions";
  switch (session.status) {
    case "live":
      return `${session.count} live ${session.count === 1 ? "session" : "sessions"}`;
    case "connecting":
      return `Connecting · ${session.count} ${session.count === 1 ? "session" : "sessions"}`;
    case "error":
      return `${session.count} ${session.count === 1 ? "session" : "sessions"} · failed`;
    default:
      return `${session.count} open ${session.count === 1 ? "session" : "sessions"}`;
  }
}

export function lampClass(session: HostSessionState): string {
  switch (session.status) {
    case "live":
      return "lamp-live";
    case "connecting":
      return "lamp-connecting";
    case "error":
      return "lamp-error";
    default:
      return "opacity-35";
  }
}

const KEY_NAMES: Record<string, string> = { "↑": "ArrowUp", "↓": "ArrowDown" };

export function matchesCombo(e: KeyboardEvent, combo: Combo): boolean {
  const key = KEY_NAMES[combo[combo.length - 1]] ?? combo[combo.length - 1];
  const mods = combo.slice(0, -1);
  const mod = IS_MAC ? e.metaKey : e.ctrlKey;
  const otherMod = IS_MAC ? e.ctrlKey : e.metaKey;
  if (mod !== mods.includes(MOD) || otherMod || e.altKey || e.shiftKey !== mods.includes("Shift")) {
    return false;
  }
  return key.length === 1 ? e.key.toLowerCase() === key.toLowerCase() : e.key === key;
}

/** Host keys work outside inputs, buttons, menus, modals and the terminal. */
export function hostKeysActive(): boolean {
  if (document.querySelector('.modal-overlay, [aria-modal="true"]')) return false;
  const active = document.activeElement as HTMLElement | null;
  if (!active || active === document.body) return true;
  if (active.closest('.xterm, [role="menu"], [role="dialog"], [role="listbox"]')) return false;
  return !active.matches(
    "input, textarea, select, button, a[href], [contenteditable='true'], [role='combobox'], [role='option'], [role='tab'], [role='menuitem']",
  );
}

/** Focusable controls of a row, outside its popovers. */
export function rowControls(row: HTMLElement): HTMLElement[] {
  return Array.from(row.querySelectorAll<HTMLElement>("button:not([disabled])")).filter(
    (el) => !el.closest('[role="menu"], [role="dialog"]'),
  );
}

const SPOKEN_KEYS: Record<string, string> = { "↑": "Up arrow", "↓": "Down arrow" };

/** Screen-reader help for the grid, generated from the shortcut table. */
export function buildGridHelp(): string {
  return [
    `${(HOST_SHORTCUTS.find((s) => s.id === "host-move")?.combos ?? []).map((c) => c.map((k) => SPOKEN_KEYS[k] ?? k).join("+")).join(", ")}: move between hosts`,
    "Right and left arrows: reach a host's actions",
    ...HOST_SHORTCUTS.filter((s) => s.id !== "host-move").map(
      (s) => `${s.combos[0].join("+")}: ${s.label.replace(/…$/, "")}`,
    ),
  ].join(". ");
}
