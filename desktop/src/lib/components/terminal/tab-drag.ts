import {
  dropZone,
  paneAt,
  zoneRect,
  type PaneBox,
  type Rect,
  type SplitSide,
} from "$lib/utils/split-layout";

export type DropTarget =
  | { kind: "strip"; beforeTabId: string | null; markerX: number }
  | { kind: "group"; groupId: string }
  | { kind: "pane"; tabId: string; side: SplitSide | "center"; rect: Rect }
  | { kind: "away" };

function inside(rect: DOMRect, x: number, y: number): boolean {
  return x >= rect.left && x <= rect.right && y >= rect.top && y <= rect.bottom;
}

export function computeDropTarget(
  tabId: string,
  x: number,
  y: number,
  stripBar: HTMLElement | null,
  tabStrip: HTMLElement | null,
  surfaceArea: HTMLElement | null,
  splitPanes: PaneBox[] | null,
  activeTabId: string | null,
): DropTarget {
  const bar = stripBar?.getBoundingClientRect();
  if (bar && inside(bar, x, y)) {
    const chip = document.elementFromPoint(x, y)?.closest<HTMLElement>("[data-group-id]");
    if (chip?.dataset.groupId) return { kind: "group", groupId: chip.dataset.groupId };
    const others = Array.from(tabStrip?.querySelectorAll<HTMLElement>("[data-tab-id]") ?? []).filter(
      (el) => el.dataset.tabId !== tabId,
    );
    let before: HTMLElement | undefined;
    let edge = bar.left;
    for (const el of others) {
      const r = el.getBoundingClientRect();
      if (x < r.left + r.width / 2) {
        before = el;
        edge = r.left;
        break;
      }
      edge = r.right;
    }
    return { kind: "strip", beforeTabId: before?.dataset.tabId ?? null, markerX: edge - bar.left - 1 };
  }

  const area = surfaceArea?.getBoundingClientRect();
  if (!area || !inside(area, x, y)) return { kind: "away" };
  const fx = (x - area.left) / area.width;
  const fy = (y - area.top) / area.height;
  const pane = (splitPanes && paneAt(splitPanes, fx, fy)) ?? {
    tabId: activeTabId ?? tabId,
    rect: { x: 0, y: 0, w: 1, h: 1 },
  };
  // A pane can't be split against itself: the middle is the only target there.
  const side =
    pane.tabId === tabId ? "center" : dropZone((fx - pane.rect.x) / pane.rect.w, (fy - pane.rect.y) / pane.rect.h);
  return { kind: "pane", tabId: pane.tabId, side, rect: zoneRect(pane.rect, side) };
}
