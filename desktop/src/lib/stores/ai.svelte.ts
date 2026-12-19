import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { AiApprovalRequest, AiHandoff, AiRun, AiStoredEvent } from "$lib/types";
import { notify } from "$lib/stores/notifications.svelte";
import {
  AI_ATTENTION,
  raiseAttention,
  resolveAttention,
  resolveAttentionPrefix,
} from "$lib/stores/attention.svelte";

/**
 * Live state of bssh AI runs. The Rust side (`commands/ai.rs`) keeps one
 * socket per `bssh ai mcp` process and pushes events:
 *  - `ai://runs`: every run, after any change (replaces the list);
 *  - `ai://event`: one timeline entry of a run;
 *  - `ai://request`: a new approval request (opens the approval dialog);
 *  - `ai-handoff`: an agent-to-human terminal handoff request.
 */

const MAX_PENDING_HANDOFFS = 32;

/** A pending request with the run it belongs to. */
export interface PendingApproval {
  run: AiRun;
  request: AiApprovalRequest;
}

type HandoffConsoleOpener = (handoff: AiHandoff) => Promise<boolean>;

let runs = $state.raw<AiRun[]>([]);
let events = $state.raw<Record<string, AiStoredEvent[]>>({});
let handoffs = $state.raw<AiHandoff[]>([]);
let dialogOpen = $state(false);
let dialogRequestId = $state<string | null>(null);
/** Requests answered here and waiting for the run to confirm: hidden from the dialog. */
let answered = $state.raw<Set<string>>(new Set());
let consoleHandoffOpener: HandoffConsoleOpener | null = null;

let unlisten: UnlistenFn[] = [];
let starting: Promise<void> | null = null;
let listenerGeneration = 0;
const loadedEventRuns = new Set<string>();
const loadingEventRuns = new Set<string>();

// ---- which part of the AI view is showing, so the sidebar and shortcuts can reach it

export type AiMode = "live" | "reports";

let viewMode = $state<AiMode>("live");
/** Run to select in the reports list, set by a deep link; AiView takes it. */
let reportTarget = $state<string | null>(null);

export function getAiMode(): AiMode {
  return viewMode;
}

export function setAiMode(mode: AiMode) {
  viewMode = mode;
}

/**
 * Make the AI view show the reports, optionally on one run. The caller also
 * switches to the "ai" tab (sidebar, shortcut, palette).
 */
export function showAiReports(runId?: string) {
  viewMode = "reports";
  if (runId) reportTarget = runId;
}

export function pendingAiReportTarget(): string | null {
  return reportTarget;
}

export function clearAiReportTarget() {
  reportTarget = null;
}

export function getAiRuns(): AiRun[] {
  return runs;
}

export function getAiRun(runId: string | null): AiRun | null {
  return runId ? (runs.find((r) => r.run_id === runId) ?? null) : null;
}

export function ensureAiEvents(runId: string): void {
  if (!runId || loadedEventRuns.has(runId) || loadingEventRuns.has(runId)) return;
  void loadEvents(runId);
}

export function getAiEvents(runId: string): AiStoredEvent[] {
  ensureAiEvents(runId);
  return events[runId] ?? [];
}

export function getAiHandoffs(): AiHandoff[] {
  return handoffs;
}

export function registerConsoleHandoffOpener(opener: HandoffConsoleOpener) {
  consoleHandoffOpener = opener;
}

const derivedPendingApprovals = $derived<PendingApproval[]>(
  runs
    .flatMap((run) => run.pending.map((request) => ({ run, request })))
    .filter((p) => !answered.has(p.request.request_id))
    .sort((a, b) => Date.parse(a.request.created_at) - Date.parse(b.request.created_at)),
);

/** Open requests across all runs, oldest first (the one nearest to expiring leads). */
export function pendingApprovals(): PendingApproval[] {
  return derivedPendingApprovals;
}

export function aiPendingCount(): number {
  return pendingApprovals().length + handoffs.length;
}

export function approvalDialogOpen(): boolean {
  return dialogOpen && pendingApprovals().length > 0;
}

/** The request the dialog shows: the chosen one, else the first waiting. */
export function currentApproval(): PendingApproval | null {
  const list = pendingApprovals();
  return list.find((p) => p.request.request_id === dialogRequestId) ?? list[0] ?? null;
}

export function openApproval(requestId?: string) {
  dialogRequestId = requestId ?? null;
  dialogOpen = true;
}

export function closeApproval() {
  dialogOpen = false;
}

/** Step through the waiting requests by `delta` (wraps). */
export function stepApproval(delta: number) {
  const list = pendingApprovals();
  if (list.length === 0) return;
  const at = Math.max(
    0,
    list.findIndex((p) => p.request.request_id === currentApproval()?.request.request_id),
  );
  dialogRequestId = list[(at + delta + list.length) % list.length].request.request_id;
}

/** Merge by `seq`: the live stream and the initial fetch can overlap. */
function mergeEvents(runId: string, incoming: AiStoredEvent[]) {
  if (incoming.length === 0) return;
  const known = events[runId] ?? [];
  const seen = new Set(known.map((e) => e.seq));
  const fresh = incoming.filter((e) => !seen.has(e.seq));
  if (fresh.length === 0) return;
  events = { ...events, [runId]: [...known, ...fresh].sort((a, b) => a.seq - b.seq) };
}

async function loadEvents(runId: string) {
  loadingEventRuns.add(runId);
  try {
    mergeEvents(runId, await invoke<AiStoredEvent[]>("ai_run_events", { runId }));
    loadedEventRuns.add(runId);
  } catch (err) {
    console.error("Failed to load AI run events", err);
  } finally {
    loadingEventRuns.delete(runId);
  }
}

function formatHandoffBody(handoff: AiHandoff): string | undefined {
  const parts: string[] = [];
  if (handoff.cwd) parts.push(`cwd: ${handoff.cwd}`);
  if (handoff.suggested_command) parts.push(`Suggested command: ${handoff.suggested_command}`);
  return parts.length > 0 ? parts.join(" · ") : undefined;
}

function syncHandoffAttention(next: AiHandoff[]) {
  const activeIds = new Set(next.map((h) => h.id));
  for (const prev of handoffs) {
    if (!activeIds.has(prev.id)) {
      resolveAttention(AI_ATTENTION.handoff(prev.id));
    }
  }
  for (const handoff of next) {
    raiseAttention({
      id: AI_ATTENTION.handoff(handoff.id),
      severity: "warning",
      title: `${handoff.agent || "AI agent"} requested handoff on ${handoff.host}: ${handoff.summary}`,
      body: formatHandoffBody(handoff),
      dismissible: true,
      action: {
        label: "Take over in Console",
        tab: "terminals",
        onAction: () => {
          void takeOverHandoff(handoff);
        },
      },
      onDismiss: () => dismissHandoff(handoff.id),
    });
  }
}

function setHandoffs(next: AiHandoff[]) {
  const bounded = next.slice(-MAX_PENDING_HANDOFFS);
  syncHandoffAttention(bounded);
  handoffs = bounded;
}

function upsertHandoff(incoming: AiHandoff) {
  if (handoffs.some((h) => h.id === incoming.id)) return;
  setHandoffs([...handoffs, incoming]);
}

function setRuns(next: AiRun[]) {
  const nextIds = new Set(next.map((r) => r.run_id));
  const known = new Set(Object.keys(events));
  const prunedEntries = Object.entries(events).filter(([id]) => nextIds.has(id));
  if (prunedEntries.length !== known.size) {
    events = Object.fromEntries(prunedEntries);
  }
  for (const id of [...loadedEventRuns]) {
    if (!nextIds.has(id)) loadedEventRuns.delete(id);
  }
  runs = next;
  // Keep handoffs across a brief disconnect; drop them when the run ended or vanished.
  const liveIds = new Set(next.map((r) => r.run_id));
  const closedRunIds = new Set(
    next.filter((r) => r.ended !== null).map((r) => r.run_id),
  );
  if (handoffs.some((h) => !liveIds.has(h.run_id))) {
    setHandoffs(handoffs.filter((h) => liveIds.has(h.run_id) && !closedRunIds.has(h.run_id)));
  }
  if (closedRunIds.size > 0 && handoffs.some((h) => closedRunIds.has(h.run_id))) {
    setHandoffs(handoffs.filter((h) => !closedRunIds.has(h.run_id)));
  }
  // Answered requests that are gone from every run are settled.
  const open = new Set(next.flatMap((r) => r.pending.map((p) => p.request_id)));
  const still = new Set([...answered].filter((id) => open.has(id)));
  if (still.size !== answered.size) answered = still;
}

/** Subscribe to the backend and load the current runs. Safe to call twice. */
export function startAi(): Promise<void> {
  if (starting) return starting;
  const gen = ++listenerGeneration;
  const run = (async () => {
    const subs = await Promise.all([
      listen<AiRun[]>("ai://runs", (e) => setRuns(e.payload)),
      listen<AiStoredEvent & { run_id: string }>("ai://event", (e) => {
        const { run_id, ...stored } = e.payload;
        mergeEvents(run_id, [stored]);
      }),
      listen<{ run_id: string; request: AiApprovalRequest }>("ai://request", (e) => {
        openApproval(e.payload.request.request_id);
      }),
      listen<{ run_id: string; message: string }>("ai://error", (e) => {
        // The run refused or failed something we sent: show those requests again.
        answered = new Set();
        notify(e.payload.message, "error");
      }),
      listen<AiHandoff>("ai-handoff", (e) => {
        upsertHandoff(e.payload);
      }),
      listen<AiHandoff[]>("ai-handoffs-changed", (e) => {
        setHandoffs(e.payload);
      }),
    ]);
    if (gen !== listenerGeneration) {
      for (const off of subs) off();
      return;
    }
    unlisten = subs;
    try {
      const [initial, initialHandoffs] = await Promise.all([
        invoke<AiRun[]>("ai_list_runs"),
        invoke<AiHandoff[]>("ai_list_handoffs").catch(() => [] as AiHandoff[]),
      ]);
      if (gen !== listenerGeneration) return;
      setRuns(initial);
      if (Array.isArray(initialHandoffs) && initialHandoffs.length > 0) {
        setHandoffs(initialHandoffs);
      }
      if (pendingApprovals().length > 0) openApproval();
    } catch (err) {
      console.error("Failed to list AI runs", err);
    }
  })().catch((err) => {
    if (starting === run) starting = null;
    console.error("Failed to start AI listeners", err);
  });
  starting = run;
  return starting;
}

let aiSettingsReloadSeq = $state(0);

/** Bumped on profile switch so AI settings panels reload the new env's policy. */
export function requestAiSettingsReload(): void {
  aiSettingsReloadSeq += 1;
}

export function getAiSettingsReloadSeq(): number {
  return aiSettingsReloadSeq;
}

/** Reload runs and handoffs after an environment switch. Safe to call from switchEnv. */
export async function reloadAi(): Promise<void> {
  events = {};
  loadedEventRuns.clear();
  loadingEventRuns.clear();
  answered = new Set();
  dialogOpen = false;
  dialogRequestId = null;
  try {
    const [initial, initialHandoffs] = await Promise.all([
      invoke<AiRun[]>("ai_list_runs"),
      invoke<AiHandoff[]>("ai_list_handoffs").catch(() => [] as AiHandoff[]),
    ]);
    setRuns(initial);
    setHandoffs(Array.isArray(initialHandoffs) ? initialHandoffs : []);
    if (pendingApprovals().length > 0) openApproval();
  } catch (err) {
    console.error("Failed to reload AI runs", err);
  }
}

export function stopAiListeners() {
  listenerGeneration += 1;
  for (const off of unlisten) off();
  unlisten = [];
  starting = null;
  loadedEventRuns.clear();
  loadingEventRuns.clear();
  resolveAttentionPrefix("ai:handoff:");
  handoffs = [];
}

export async function dismissHandoff(id: string): Promise<void> {
  resolveAttention(AI_ATTENTION.handoff(id));
  handoffs = handoffs.filter((h) => h.id !== id);
  try {
    await invoke("ai_dismiss_handoff", { id });
  } catch (err) {
    console.error("Failed to dismiss AI handoff", err);
  }
}

/**
 * Dismiss the handoff notice, open or focus a Console tab for `handoff.host`,
 * and attach the handoff context banner without auto-executing any command.
 */
export async function takeOverHandoff(handoff: AiHandoff): Promise<boolean> {
  await dismissHandoff(handoff.id);
  if (!consoleHandoffOpener) {
    notify("Console handoff is not ready yet.", "error");
    return false;
  }
  return consoleHandoffOpener(handoff);
}

/** Approve or deny one request. Throws the backend's message on failure. */
export async function decideApproval(
  runId: string,
  requestId: string,
  approve: boolean,
  reason?: string,
  grantMinutes?: number,
) {
  await invoke("ai_decide", {
    runId,
    requestId,
    approve,
    reason: reason?.trim() ? reason.trim() : null,
    grantMinutes: grantMinutes ?? null,
  });
  answered = new Set([...answered, requestId]);
}

export async function stopAiRun(runId: string) {
  await invoke("ai_stop", { runId });
}

export async function stopAllAiRuns(): Promise<number> {
  return invoke<number>("ai_stop_all");
}

export async function resumeAiRun(runId: string) {
  await invoke("ai_resume", { runId });
}

export async function revokeAiGrant(runId: string, grantId: string) {
  await invoke("ai_revoke_grant", { runId, grantId });
}
