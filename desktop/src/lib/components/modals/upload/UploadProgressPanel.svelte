<script lang="ts">
  import {
    Ban,
    CircleCheck,
    CircleX,
    Clock,
    LoaderCircle,
    RefreshCw,
    TriangleAlert,
    Upload,
  } from "lucide-svelte";
  import { formatBytes } from "$lib/utils/format";
  import {
    barClass,
    percentOf,
    statusClass,
    statusLabel,
    type HostSummary,
    type OverallProgress,
    type UploadGroup,
    type UploadRow,
  } from "./uploadTypes";

  interface Props {
    jobError: string | null;
    running: boolean;
    hasRun: boolean;
    cancelling: boolean;
    failedCount: number;
    hostSummary: HostSummary;
    overall: OverallProgress;
    groups: UploadGroup[];
    onCancelUpload: () => void;
    onRetryFailed: () => void;
  }

  let {
    jobError,
    running,
    hasRun,
    cancelling,
    failedCount,
    hostSummary,
    overall,
    groups,
    onCancelUpload,
    onRetryFailed,
  }: Props = $props();
</script>

{#snippet statusIcon(row: UploadRow)}
  {#if row.status === "done"}
    <CircleCheck size={15} class="shrink-0 text-success" aria-hidden="true" />
  {:else if row.status === "failed"}
    <CircleX size={15} class="shrink-0 text-error" aria-hidden="true" />
  {:else if row.status === "cancelled"}
    <Ban size={15} class="shrink-0 text-muted" aria-hidden="true" />
  {:else if row.status === "uploading"}
    <LoaderCircle size={15} class="shrink-0 animate-spin text-accent" aria-hidden="true" />
  {:else}
    <Clock size={15} class="shrink-0 text-faint" aria-hidden="true" />
  {/if}
{/snippet}

<div class="min-h-0 flex-1 overflow-y-auto p-4">
  {#if jobError}
    <div class="alert alert-error mb-3" role="alert">
      <TriangleAlert size={14} class="mt-0.5 shrink-0" aria-hidden="true" />
      <span>{jobError}</span>
    </div>
  {/if}

  {#if running || hasRun}
    <div class="mb-3 flex items-center gap-3">
      <span class="text-sm font-medium text-primary">
        {#if running}Uploading{:else}Results{/if}
      </span>
      <span class="flex items-center gap-1.5 text-xs tabular-nums text-muted">
        <span>{hostSummary.done} of {hostSummary.total} hosts done</span>
        {#if hostSummary.failed > 0}
          <span aria-hidden="true">·</span>
          <span class="text-error">{hostSummary.failed} failed</span>
        {/if}
        {#if hostSummary.cancelled > 0}
          <span aria-hidden="true">·</span>
          <span>{hostSummary.cancelled} cancelled</span>
        {/if}
      </span>
      <div class="ml-auto flex items-center gap-2">
        {#if running}
          <button type="button" class="btn btn-danger btn-sm" disabled={cancelling} onclick={onCancelUpload}>
            {#if cancelling}
              <span class="spinner size-3"></span>
              Cancelling…
            {:else}
              Cancel
            {/if}
          </button>
        {:else if failedCount > 0}
          <button type="button" class="btn btn-secondary btn-sm" onclick={onRetryFailed}>
            <RefreshCw size={14} />
            Retry failed
          </button>
        {/if}
      </div>
    </div>

    {#if running}
      <div class="mb-3 flex items-center gap-3">
        <div
          class="h-1.5 min-w-0 flex-1 overflow-hidden rounded-full bg-surface-hover"
          role="progressbar"
          aria-label="Overall upload progress"
          aria-valuemin="0"
          aria-valuemax="100"
          aria-valuenow={overall.pct ?? undefined}
        >
          <div
            class="h-full rounded-full bg-accent transition-[width] duration-fast"
            style="width: {overall.pct ?? 30}%"
          ></div>
        </div>
        <span class="shrink-0 font-mono text-xs tabular-nums text-muted">
          {formatBytes(overall.done)}{#if overall.known > 0}/{formatBytes(overall.total)}{/if}
        </span>
      </div>
    {/if}

    <div class="table-wrap">
      {#each groups as group (group.path)}
        <div class="border-b border-border-subtle bg-surface-subtle px-4 py-1.5">
          <span class="truncate font-mono text-xs text-muted" title={group.path}>{group.path}</span>
        </div>
        {#each group.rows as row (row.connectionId)}
          {@const pct = percentOf(row)}
          <div class="flex flex-col gap-1.5 px-4 py-2.5">
            <div class="flex items-center gap-3">
              {@render statusIcon(row)}
              <span class="shrink-0 text-sm text-primary">{row.name}</span>
              <span class="min-w-0 truncate font-mono text-xs text-muted">{row.host}</span>
              {#if row.viaScp}
                <span class="badge badge-neutral">via SCP</span>
              {/if}
              <span class="ml-auto shrink-0 text-xs {statusClass(row.status)}">
                {statusLabel(row.status)}
              </span>
            </div>

            {#if row.status !== "queued"}
              <div class="flex items-center gap-3">
                <div
                  class="h-1 min-w-0 flex-1 overflow-hidden rounded-full bg-surface-hover"
                  role="progressbar"
                  aria-label="Upload progress for {row.name}"
                  aria-valuemin="0"
                  aria-valuemax="100"
                  aria-valuenow={pct ?? undefined}
                >
                  <div
                    class="h-full rounded-full {barClass(row.status)} transition-[width] duration-fast"
                    style="width: {row.status === 'done'
                      ? '100%'
                      : pct !== null
                        ? `${pct}%`
                        : row.status === 'uploading'
                          ? '30%'
                          : '0%'}"
                  ></div>
                </div>
                <span class="shrink-0 font-mono text-xs tabular-nums text-muted">
                  {#if row.status === "uploading"}
                    {formatBytes(row.bytesDone)}{#if row.bytesTotal}/{formatBytes(row.bytesTotal)}{/if}
                    {#if row.speed > 0}· {formatBytes(row.speed)}/s{/if}
                  {:else if row.status === "done"}
                    {formatBytes(row.bytes)}{#if row.files > 0} · {row.files}
                      file{row.files === 1 ? "" : "s"}{/if}
                  {/if}
                </span>
              </div>
            {/if}

            {#if row.error}
              <p class="m-0 pl-7 text-xs text-error">{row.error}</p>
            {/if}
          </div>
        {/each}
      {/each}
    </div>
  {:else}
    <div class="empty-state py-12">
      <div class="empty-state-icon"><Upload size={18} aria-hidden="true" /></div>
      <div class="empty-state-title">No upload yet</div>
      <div class="empty-state-desc">
        Pick the files to send, choose the destination, then select the hosts.
      </div>
    </div>
  {/if}
</div>
