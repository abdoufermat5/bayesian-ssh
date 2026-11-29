<script lang="ts">
  import { Check, ChevronRight, Copy, Download } from "lucide-svelte";
  import CustomSelect from "$lib/components/ui/CustomSelect.svelte";
  import {
    EXPORT_OPTIONS,
    type BatchExecHostResult,
    type ExportFormat,
    type OutputTab,
  } from "./batchTypes";

  interface Props {
    running: boolean;
    selectedCount: number;
    timeoutSecs: number;
    results: BatchExecHostResult[] | null;
    failedCount: number;
    expandedResults: { has(id: string): boolean };
    outputTab: OutputTab;
    exportFormat: ExportFormat;
    copiedId: string | null;
    onToggleExpanded: (id: string) => void;
    onCopyOutput: (r: BatchExecHostResult) => void;
    onExportResults: () => void;
  }

  let {
    running,
    selectedCount,
    timeoutSecs,
    results,
    failedCount,
    expandedResults,
    outputTab = $bindable(),
    exportFormat = $bindable(),
    copiedId,
    onToggleExpanded,
    onCopyOutput,
    onExportResults,
  }: Props = $props();
</script>

{#snippet resultOutput(r: BatchExecHostResult)}
  {@const showOut = outputTab !== "stderr" && r.stdout}
  {@const showErr = outputTab !== "stdout" && r.stderr}
  <div class="relative">
    <button
      type="button"
      class="btn-icon btn-icon-sm absolute right-1.5 top-1.5"
      aria-label="Copy output of {r.name}"
      title="Copy output"
      onclick={() => onCopyOutput(r)}
    >
      {#if copiedId === r.connection_id}
        <Check size={14} class="text-success" />
      {:else}
        <Copy size={14} />
      {/if}
    </button>
    <div class="code-block max-h-72 overflow-y-auto pr-9">
      {#if showOut}
        <pre class="m-0 whitespace-pre-wrap break-words font-mono">{r.stdout}</pre>
      {/if}
      {#if showErr}
        <pre class="m-0 whitespace-pre-wrap break-words font-mono text-error {showOut ? 'mt-2 border-t border-border pt-2' : ''}">{r.stderr}</pre>
      {/if}
      {#if !showOut && !showErr}
        <span class="text-muted">No {outputTab === "all" ? "output" : outputTab} (exit {r.exit_code})</span>
      {/if}
    </div>
  </div>
{/snippet}

<div class="min-h-0 flex-1 overflow-y-auto p-4">
  {#if running}
    <div class="empty-state py-12">
      <span class="spinner mb-3 size-5 text-accent"></span>
      <div class="empty-state-title">Running on {selectedCount} host{selectedCount === 1 ? "" : "s"}</div>
      <div class="empty-state-desc">Each host times out after {timeoutSecs}s.</div>
    </div>
  {:else if results}
    <div class="mb-2 flex items-center gap-3">
      <span class="text-sm font-medium text-primary">Results</span>
      <span class="flex items-center gap-1.5 text-xs tabular-nums text-muted">
        <span>{results.length - failedCount} passed</span>
        {#if failedCount > 0}
          <span aria-hidden="true">·</span>
          <span class="text-error">{failedCount} failed</span>
        {/if}
      </span>
      <div class="ml-auto flex items-center gap-2">
        <div class="segmented h-7" role="group" aria-label="Output stream">
          {#each [["all", "All"], ["stdout", "stdout"], ["stderr", "stderr"]] as [value, label] (value)}
            <button
              type="button"
              class="segmented-item {outputTab === value ? 'segmented-item-active' : ''}"
              aria-pressed={outputTab === value}
              onclick={() => (outputTab = value as OutputTab)}
            >
              {label}
            </button>
          {/each}
        </div>
        <CustomSelect
          id="batch-export-format"
          ariaLabel="Export format"
          options={EXPORT_OPTIONS}
          value={exportFormat}
          onChange={(v) => (exportFormat = v as ExportFormat)}
          size="sm"
          class="w-32"
        />
        <button type="button" class="btn btn-secondary btn-sm" onclick={onExportResults}>
          <Download size={14} />
          Export
        </button>
      </div>
    </div>

    <div class="table-wrap">
      {#each results as r, i (r.connection_id)}
        {@const open = expandedResults.has(r.connection_id)}
        <div class={i > 0 ? "border-t border-border-subtle" : ""}>
          <button
            type="button"
            class="flex h-11 w-full cursor-pointer items-center gap-3 px-4 text-left text-sm transition-colors duration-fast hover:bg-surface-hover"
            aria-expanded={open}
            onclick={() => onToggleExpanded(r.connection_id)}
          >
            <ChevronRight
              size={14}
              class="shrink-0 text-muted transition-transform duration-fast {open ? 'rotate-90' : ''}"
            />
            <span class="w-16 shrink-0">
              <span class="badge {r.success ? 'badge-success' : 'badge-error'}">exit {r.exit_code}</span>
            </span>
            <span class="truncate text-primary">{r.name}</span>
            <span class="min-w-0 truncate font-mono text-xs text-muted">{r.user}@{r.host}</span>
            <span class="ml-auto shrink-0 font-mono text-xs tabular-nums text-muted">{r.duration_ms} ms</span>
          </button>
          {#if open}
            <div class="px-4 pb-3 pl-11">
              {@render resultOutput(r)}
            </div>
          {/if}
        </div>
      {/each}
    </div>
  {:else}
    <div class="empty-state py-12">
      <div class="empty-state-title">No results yet</div>
      <div class="empty-state-desc">Pick hosts, enter a command, then preview it with a dry run before running it for real.</div>
    </div>
  {/if}
</div>
