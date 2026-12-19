import { invoke } from "@tauri-apps/api/core";
import type {
  SaveSnippetInput,
  SnippetItem,
  SnippetParam,
  SnippetPreview,
  SnippetRisk,
} from "$lib/types";

let items = $state.raw<SnippetItem[]>([]);
let loading = $state(false);
let loaded = $state(false);
let error = $state<string | null>(null);
let drawerOpen = $state(false);
let inFlightLoad: Promise<SnippetItem[]> | null = null;
let loadGeneration = 0;

const PLACEHOLDER_RE = /\{\{\s*([A-Za-z_][A-Za-z0-9_-]*)\s*\}\}/g;

/** Extract ordered, deduplicated `{{param}}` placeholder names from a command body. */
export function extractPlaceholderNames(body: string): string[] {
  const seen = new Set<string>();
  const names: string[] = [];
  for (const match of body.matchAll(PLACEHOLDER_RE)) {
    const name = match[1];
    if (name && !seen.has(name)) {
      seen.add(name);
      names.push(name);
    }
  }
  return names;
}

/**
 * Return the full ordered parameter list for a snippet: declared `params` first,
 * followed by any undeclared `{{placeholder}}` found in `body` (treated as
 * required, POSIX-quoted).
 */
export function effectiveSnippetParams(snippet: SnippetItem): SnippetParam[] {
  const byName = new Map(snippet.params.map((p) => [p.name, p]));
  const bodyNames = extractPlaceholderNames(snippet.body);
  const out: SnippetParam[] = [...snippet.params];
  for (const name of bodyNames) {
    if (!byName.has(name)) {
      out.push({
        name,
        description: null,
        default: null,
        required: true,
        choices: [],
        raw: false,
      });
    }
  }
  return out;
}

export function snippetHasParams(snippet: SnippetItem): boolean {
  return snippet.params.length > 0 || extractPlaceholderNames(snippet.body).length > 0;
}

export function snippetRiskMeta(risk: SnippetRisk): {
  label: string;
  badgeClass: string;
  description: string;
} {
  switch (risk) {
    case "readonly":
      return {
        label: "readonly",
        badgeClass: "badge-success",
        description: "Inspect-only command with no expected state change.",
      };
    case "mutating":
      return {
        label: "mutating",
        badgeClass: "badge-warning",
        description: "Changes host state. Requires confirmation when run on more than one host.",
      };
    case "destructive":
      return {
        label: "destructive",
        badgeClass: "badge-error",
        description: "Potentially destructive operation. Always requires explicit confirmation.",
      };
  }
}

/** Simple subsequence fuzzy matcher returning a positive score or null if no match. */
function fuzzySubsequenceScore(needle: string, haystack: string): number | null {
  if (!needle) return 0;
  let nIdx = 0;
  let score = 0;
  let streak = 0;
  for (let hIdx = 0; hIdx < haystack.length && nIdx < needle.length; hIdx++) {
    if (haystack[hIdx] === needle[nIdx]) {
      nIdx++;
      streak++;
      const atBoundary = hIdx === 0 || /[\s/_.:-]/.test(haystack[hIdx - 1]);
      score += 5 + streak * 3 + (atBoundary ? 8 : 0);
    } else {
      streak = 0;
    }
  }
  return nIdx === needle.length ? score : null;
}

function usageRecencyBoost(snippet: SnippetItem, nowMs: number): number {
  const usageBoost = Math.log1p(Math.max(0, snippet.usage_count)) * 25;
  let recencyBoost = 0;
  if (snippet.last_used) {
    const lastMs = Date.parse(snippet.last_used);
    if (!Number.isNaN(lastMs)) {
      const ageDays = Math.max(0, (nowMs - lastMs) / 86_400_000);
      recencyBoost = 20 / (1 + ageDays / 7);
    }
  }
  return usageBoost + recencyBoost;
}

/**
 * Filter and rank snippets by fuzzy query match combined with `usage_count` and
 * `last_used` recency.
 */
export function rankSnippets(
  query: string,
  list: readonly SnippetItem[] = items,
  nowMs: number = Date.now(),
): SnippetItem[] {
  const q = query.trim().toLowerCase();
  const scored: Array<{ item: SnippetItem; score: number }> = [];

  for (const item of list) {
    const boost = usageRecencyBoost(item, nowMs);
    if (!q) {
      scored.push({ item, score: boost });
      continue;
    }

    const name = item.name.toLowerCase();
    const desc = (item.description ?? "").toLowerCase();
    const body = item.body.toLowerCase();
    const tags = item.tags.map((t) => t.toLowerCase());

    let matchScore: number | null = null;
    if (name === q) {
      matchScore = 1000;
    } else if (name.startsWith(q)) {
      matchScore = 600 - (name.length - q.length);
    } else if (name.includes(q)) {
      matchScore = 350;
    } else if (tags.some((t) => t === q || t.includes(q))) {
      matchScore = 240;
    } else if (desc.includes(q) || body.includes(q)) {
      matchScore = 160;
    } else {
      const combined = `${name} ${tags.join(" ")} ${desc} ${body}`;
      const fuzzy = fuzzySubsequenceScore(q, combined);
      if (fuzzy !== null) matchScore = fuzzy;
    }

    if (matchScore !== null) {
      scored.push({ item, score: matchScore + boost });
    }
  }

  scored.sort((a, b) => {
    if (b.score !== a.score) return b.score - a.score;
    if (b.item.usage_count !== a.item.usage_count) return b.item.usage_count - a.item.usage_count;
    const aLast = a.item.last_used ? Date.parse(a.item.last_used) : 0;
    const bLast = b.item.last_used ? Date.parse(b.item.last_used) : 0;
    if (bLast !== aLast) return bLast - aLast;
    return a.item.name.localeCompare(b.item.name);
  });

  return scored.map((entry) => entry.item);
}

/** Drop cached snippets so a profile switch cannot keep showing the previous env. */
export function resetSnippetsForEnvSwitch(): void {
  loadGeneration += 1;
  items = [];
  loaded = false;
  error = null;
  inFlightLoad = null;
}

export function loadSnippets(force = false): Promise<SnippetItem[]> {
  if (inFlightLoad && !force) return inFlightLoad;
  loading = true;
  error = null;
  const gen = ++loadGeneration;
  const req = invoke<SnippetItem[]>("list_snippets")
    .then((fetched) => {
      if (gen !== loadGeneration) return items;
      items = Array.isArray(fetched) ? fetched : [];
      loaded = true;
      return items;
    })
    .catch((err) => {
      if (gen !== loadGeneration) return items;
      error = String(err);
      throw err;
    })
    .finally(() => {
      if (inFlightLoad === req) inFlightLoad = null;
      if (gen === loadGeneration) loading = false;
    });
  inFlightLoad = req;
  return req;
}

export async function saveSnippet(input: SaveSnippetInput): Promise<SnippetItem> {
  const saved = await invoke<SnippetItem>("save_snippet", { snippet: input });
  const existingIdx = items.findIndex((s) => s.id === saved.id);
  if (existingIdx >= 0) {
    const next = [...items];
    next[existingIdx] = saved;
    items = next;
  } else {
    items = [saved, ...items];
  }
  loaded = true;
  return saved;
}

export async function deleteSnippet(idOrName: string): Promise<boolean> {
  const removed = await invoke<boolean>("delete_snippet", { idOrName });
  if (removed) {
    items = items.filter((s) => s.id !== idOrName && s.name !== idOrName);
  }
  return removed;
}

export async function renderSnippetPreview(
  idOrName: string,
  paramsMap: Record<string, string>,
  targetCount: number,
): Promise<SnippetPreview> {
  return invoke<SnippetPreview>("render_snippet_preview", {
    idOrName,
    paramsMap,
    targetCount,
  });
}

export async function recordSnippetUse(idOrName: string): Promise<void> {
  await invoke("record_snippet_use", { idOrName });
  const now = new Date().toISOString();
  items = items.map((s) =>
    s.id === idOrName || s.name === idOrName
      ? { ...s, usage_count: s.usage_count + 1, last_used: now }
      : s,
  );
}

export function toggleSnippetsDrawer(): void {
  drawerOpen = !drawerOpen;
}

export function setSnippetsDrawerOpen(open: boolean): void {
  drawerOpen = open;
}

export function getSnippetsState() {
  return {
    get items(): readonly SnippetItem[] {
      return items;
    },
    get loading(): boolean {
      return loading;
    },
    get loaded(): boolean {
      return loaded;
    },
    get error(): string | null {
      return error;
    },
    get drawerOpen(): boolean {
      return drawerOpen;
    },
  };
}
