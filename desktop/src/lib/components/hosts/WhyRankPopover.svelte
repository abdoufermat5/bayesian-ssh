<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { BarChart3, X } from "lucide-svelte";
  import type { Connection, ConnectionRankExplanation } from "$lib/types";
  import { formatRelative } from "$lib/utils/timezone";
  import AnchoredPopover from "./AnchoredPopover.svelte";

  interface Props {
    connection: Connection;
    /** When provided, anchors the popover to the triggering control; otherwise renders centered. */
    anchor?: HTMLElement | null;
    /** Active search query, if any. */
    query?: string | null;
    onClose: () => void;
  }

  let { connection, anchor = null, query = null, onClose }: Props = $props();

  const WEEKDAYS = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"] as const;

  let loading = $state(true);
  let error = $state<string | null>(null);
  let data = $state.raw<ConnectionRankExplanation | null>(null);
  let popoverEl = $state<HTMLDivElement>();

  $effect(() => {
    const targetId = connection.id || connection.name;
    const activeQuery = query?.trim() || null;
    loading = true;
    error = null;
    let cancelled = false;
    invoke<ConnectionRankExplanation>("explain_connection_rank", {
      nameOrId: targetId,
      query: activeQuery,
    })
      .then((res) => {
        if (!cancelled) {
          data = res;
          loading = false;
        }
      })
      .catch((err) => {
        if (!cancelled) {
          error = String(err);
          loading = false;
        }
      });
    return () => {
      cancelled = true;
    };
  });

  $effect(() => {
    if (popoverEl) {
      requestAnimationFrame(() => popoverEl?.focus({ preventScroll: true }));
    }
  });

  function abbreviateHome(path: string): string {
    return path.replace(/^\/(?:home|Users)\/[^/]+(?=\/|$)/, "~");
  }

  function coreBarWidth(value: number, max = 1.0): number {
    if (!Number.isFinite(value) || value <= 0) return 0;
    return Math.min(100, Math.max(4, Math.round((value / max) * 100)));
  }

  function lrBarWidth(lr: number | null | undefined): number {
    if (lr == null || !Number.isFinite(lr) || lr <= 0) return 0;
    // Map likelihood ratio [0.25 .. 4.0+] cleanly onto [10% .. 100%] via log2.
    const normalized = (Math.log2(Math.max(0.25, Math.min(8, lr))) + 2) / 5;
    return Math.min(100, Math.max(8, Math.round(normalized * 100)));
  }

  function lrTone(lr: number | null | undefined): "boost" | "dampen" | "none" {
    if (lr == null || !Number.isFinite(lr)) return "none";
    return lr >= 1.0 ? "boost" : "dampen";
  }

  interface FactorRow {
    id: string;
    label: string;
    valueText: string;
    detail: string;
    widthPct: number;
    tone: "core" | "boost" | "dampen" | "none";
  }

  const coreFactors = $derived.by((): FactorRow[] => {
    if (!data) return [];
    const b = data.breakdown;
    const sessionsWord = b.total_w === 1 ? "session" : "sessions";
    const recencyDetail = data.last_used ? `last used ${formatRelative(data.last_used)}` : "never used";
    const successPct = Math.round(Math.max(0, Math.min(1, (b.success - 0.5) * 2)) * 100);
    const rows: FactorRow[] = [
      {
        id: "frequency",
        label: "Frequency prior",
        valueText: b.prior.toFixed(2),
        detail: `${b.total_w} recent ${sessionsWord}`,
        widthPct: coreBarWidth(b.prior, 1.0),
        tone: "core",
      },
      {
        id: "recency",
        label: "Recency",
        valueText: b.recency.toFixed(2),
        detail: recencyDetail,
        widthPct: coreBarWidth(b.recency, 1.0),
        tone: "core",
      },
      {
        id: "success",
        label: "Success rate",
        valueText: b.success.toFixed(2),
        detail: `${successPct}% healthy`,
        widthPct: coreBarWidth(b.success, 1.0),
        tone: "core",
      },
    ];
    if (data.query || b.likelihood < 0.999) {
      rows.push({
        id: "likelihood",
        label: "Query match",
        valueText: b.likelihood.toFixed(2),
        detail: data.query ? `query "${data.query}"` : "match quality",
        widthPct: coreBarWidth(b.likelihood, 1.0),
        tone: "core",
      });
    }
    return rows;
  });

  const contextFactors = $derived.by((): FactorRow[] => {
    if (!data) return [];
    const b = data.breakdown;
    const ctx = data.context;
    const sessionsWord = b.total_w === 1 ? "session" : "sessions";

    const repoLabel = ctx.git_root
      ? `Git repo · ${abbreviateHome(ctx.git_root)}`
      : ctx.cwd
        ? `Dir · ${abbreviateHome(ctx.cwd)}`
        : "Git repo / dir";
    const repoDetail =
      b.repo != null
        ? `${b.repo_hits} of ${b.total_w} ${sessionsWord}`
        : !data.prediction_enabled
          ? "prediction disabled"
          : !data.capture_cwd
            ? "cwd capture disabled"
            : !ctx.git_root && !ctx.cwd
              ? "no directory context"
              : `${b.repo_hits} of ${b.total_w} ${sessionsWord}`;

    const branchLabel = ctx.git_branch ? `Branch · ${ctx.git_branch}` : "Git branch";
    const branchHits = b.branch_hits ?? 0;
    const branchDetail =
      b.branch != null
        ? `${branchHits} of ${b.total_w}`
        : !data.prediction_enabled
          ? "prediction disabled"
          : !ctx.git_branch
            ? "not on a git branch"
            : `${branchHits} of ${b.total_w}`;

    const hourLabel =
      ctx.hour != null ? `Time of day · ${String(ctx.hour).padStart(2, "0")}:00 ±1` : "Time of day";
    const hourDetail =
      b.hour != null
        ? `${b.hour_hits} of ${b.total_w}`
        : !data.prediction_enabled
          ? "prediction disabled"
          : `${b.hour_hits} of ${b.total_w}`;

    const weekdayLabel =
      ctx.weekday != null ? `Weekday · ${WEEKDAYS[ctx.weekday % 7]}` : "Weekday";
    const weekdayHits = b.weekday_hits ?? 0;
    const weekdayDetail =
      b.weekday != null
        ? `${weekdayHits} of ${b.total_w}`
        : !data.prediction_enabled
          ? "prediction disabled"
          : `${weekdayHits} of ${b.total_w}`;

    const afterLabel = data.prev_connection_name
      ? `After · ${data.prev_connection_name}`
      : "After previous";
    const afterDetail =
      b.after_prev != null
        ? `${b.after_prev_hits} of ${b.total_w}`
        : !data.prediction_enabled
          ? "prediction disabled"
          : !ctx.prev_connection_id
            ? "no previous session in 30m"
            : `${b.after_prev_hits} of ${b.total_w}`;

    const networkLabel = ctx.network_context ? `Network · ${ctx.network_context}` : "Network";
    const networkHits = b.network_hits ?? 0;
    const networkDetail =
      b.network != null
        ? `${networkHits} of ${b.total_w}`
        : !data.prediction_enabled
          ? "prediction disabled"
          : !ctx.network_context
            ? "no VPN/overlay interface"
            : `${networkHits} of ${b.total_w}`;

    return [
      {
        id: "repo",
        label: repoLabel,
        valueText: b.repo != null ? `×${b.repo.toFixed(2)}` : "—",
        detail: repoDetail,
        widthPct: lrBarWidth(b.repo),
        tone: lrTone(b.repo),
      },
      {
        id: "branch",
        label: branchLabel,
        valueText: b.branch != null ? `×${b.branch.toFixed(2)}` : "—",
        detail: branchDetail,
        widthPct: lrBarWidth(b.branch),
        tone: lrTone(b.branch),
      },
      {
        id: "hour",
        label: hourLabel,
        valueText: b.hour != null ? `×${b.hour.toFixed(2)}` : "—",
        detail: hourDetail,
        widthPct: lrBarWidth(b.hour),
        tone: lrTone(b.hour),
      },
      {
        id: "weekday",
        label: weekdayLabel,
        valueText: b.weekday != null ? `×${b.weekday.toFixed(2)}` : "—",
        detail: weekdayDetail,
        widthPct: lrBarWidth(b.weekday),
        tone: lrTone(b.weekday),
      },
      {
        id: "after_prev",
        label: afterLabel,
        valueText: b.after_prev != null ? `×${b.after_prev.toFixed(2)}` : "—",
        detail: afterDetail,
        widthPct: lrBarWidth(b.after_prev),
        tone: lrTone(b.after_prev),
      },
      {
        id: "network",
        label: networkLabel,
        valueText: b.network != null ? `×${b.network.toFixed(2)}` : "—",
        detail: networkDetail,
        widthPct: lrBarWidth(b.network),
        tone: lrTone(b.network),
      },
    ];
  });

  function onCenteredKeydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onClose();
    }
  }
</script>

{#snippet body()}
  <div class="why-popover flex flex-col gap-3 p-3.5 text-sm">
    <div class="flex items-start justify-between gap-2">
      <div class="flex min-w-0 flex-col gap-0.5">
        <div class="flex items-center gap-1.5">
          <BarChart3 size={14} class="shrink-0 text-accent" aria-hidden="true" />
          <h2 class="m-0 truncate text-sm font-semibold text-primary">
            Why {connection.name} is ranked here
          </h2>
        </div>
        <p class="m-0 truncate font-mono text-2xs text-muted">
          {connection.user}@{connection.host}
        </p>
      </div>
      <button
        type="button"
        class="btn-icon btn-icon-sm shrink-0"
        onclick={onClose}
        aria-label="Close"
        title="Close"
      >
        <X size={14} />
      </button>
    </div>

    {#if loading}
      <div class="flex flex-col gap-2 py-2" role="status" aria-busy="true" aria-label="Calculating rank breakdown">
        <div class="skeleton h-4 w-44"></div>
        <div class="skeleton h-3 w-full"></div>
        <div class="skeleton h-3 w-full"></div>
        <div class="skeleton h-3 w-3/4"></div>
      </div>
    {:else if error}
      <div class="alert alert-error" role="alert">
        <span class="text-xs">Could not explain rank: {error}</span>
      </div>
    {:else if data}
      <div class="flex flex-wrap items-center gap-1.5 rounded-md border border-border-subtle bg-surface-subtle px-2.5 py-2">
        <span class="badge badge-accent badge-mono" data-why-rank>
          Rank #{data.rank} of {data.total_connections}
        </span>
        <span class="badge badge-neutral badge-mono" data-why-score>
          Score {data.score.toFixed(2)}
        </span>
        {#if data.query}
          <span class="badge badge-neutral font-mono">Query: {data.query}</span>
        {/if}
        <p class="m-0 w-full pt-0.5 text-xs text-secondary">{data.reason}</p>
      </div>

      <div class="flex flex-col gap-2">
        <div class="section-label">Base signals</div>
        <div class="flex flex-col gap-1.5">
          {#each coreFactors as row (row.id)}
            <div class="flex flex-col gap-0.5" data-why-factor={row.id}>
              <div class="flex items-baseline justify-between gap-2 text-xs">
                <span class="truncate font-medium text-primary" title={row.label}>{row.label}</span>
                <span class="flex shrink-0 items-baseline gap-2">
                  <span class="text-2xs text-muted">{row.detail}</span>
                  <span class="w-11 text-right font-mono tabular-nums text-primary">{row.valueText}</span>
                </span>
              </div>
              <div class="why-bar-track" aria-hidden="true">
                <div class="why-bar-fill why-bar-core" style="width: {row.widthPct}%"></div>
              </div>
            </div>
          {/each}
        </div>
      </div>

      <div class="flex flex-col gap-2 border-t border-border-subtle pt-2.5">
        <div class="flex items-center justify-between gap-2">
          <span class="section-label">Context signals</span>
          <span
            class="badge badge-mono {data.breakdown.context_factor >= 1.0 ? 'badge-accent' : 'badge-warning'}"
            data-why-context-factor
          >
            ×{data.breakdown.context_factor.toFixed(2)}
          </span>
        </div>
        <div class="flex flex-col gap-1.5">
          {#each contextFactors as row (row.id)}
            <div class="flex flex-col gap-0.5" data-why-factor={row.id}>
              <div class="flex items-baseline justify-between gap-2 text-xs">
                <span
                  class="min-w-0 truncate {row.tone === 'none' ? 'text-muted' : 'font-medium text-primary'}"
                  title={row.label}
                >
                  {row.label}
                </span>
                <span class="flex shrink-0 items-baseline gap-2">
                  <span class="text-2xs text-muted">{row.detail}</span>
                  <span
                    class="w-11 text-right font-mono tabular-nums {row.tone === 'boost'
                      ? 'text-success'
                      : row.tone === 'dampen'
                        ? 'text-warning'
                        : 'text-muted'}"
                  >
                    {row.valueText}
                  </span>
                </span>
              </div>
              <div class="why-bar-track" aria-hidden="true">
                {#if row.widthPct > 0}
                  <div
                    class="why-bar-fill {row.tone === 'boost' ? 'why-bar-boost' : 'why-bar-dampen'}"
                    style="width: {row.widthPct}%"
                  ></div>
                {/if}
              </div>
            </div>
          {/each}
        </div>
      </div>
    {/if}
  </div>
{/snippet}

{#if anchor}
  <AnchoredPopover
    {anchor}
    role="dialog"
    label="Why this rank: {connection.name}"
    width={384}
    bind:element={popoverEl}
    {onClose}
  >
    {@render body()}
  </AnchoredPopover>
{:else}
  <div
    class="fixed inset-0 z-[210] flex items-center justify-center bg-overlay px-4"
    style="animation: fade-in 120ms ease-out"
    role="presentation"
    onpointerdown={(e) => {
      if (e.target === e.currentTarget) onClose();
    }}
  >
    <div
      bind:this={popoverEl}
      class="popover w-full max-w-[400px] outline-none"
      role="dialog"
      aria-modal="true"
      aria-label="Why this rank: {connection.name}"
      tabindex="-1"
      onkeydown={onCenteredKeydown}
    >
      {@render body()}
    </div>
  </div>
{/if}

<style>
  .why-bar-track {
    height: 5px;
    width: 100%;
    overflow: hidden;
    border-radius: 9999px;
    background: var(--color-surface-active);
  }
  .why-bar-fill {
    height: 100%;
    border-radius: 9999px;
    transition: width 160ms var(--ease-out);
  }
  .why-bar-core {
    background: var(--color-accent);
  }
  .why-bar-boost {
    background: var(--color-success);
  }
  .why-bar-dampen {
    background: var(--color-warning);
  }
</style>
