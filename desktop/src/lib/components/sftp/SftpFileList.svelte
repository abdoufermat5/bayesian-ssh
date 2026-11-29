<script lang="ts">
  import {
    ArrowUp,
    Check,
    Copy,
    Download,
    Folder,
    HardDrive,
    Pencil,
    Trash2,
  } from "lucide-svelte";
  import type { Connection } from "$lib/types";
  import { formatBytes } from "$lib/utils/format";
  import { getFileIcon, type RemoteFileEntry } from "./sftpUtils";

  interface Props {
    isConnected: boolean;
    loading: boolean;
    errorMsg: string | null;
    selectedConnection: Connection | null;
    currentPath: string;
    filterQuery: string;
    debouncedFilterQuery: string;
    viewMode: "list" | "grid";
    filteredEntries: RemoteFileEntry[];
    hiddenCount: number;
    canGoUp: boolean;
    selectedPath: string | null;
    copiedPath: string | null;
    downloadingPaths: Record<string, boolean>;
    onRetry: () => void;
    onConnect: () => void;
    onClearFilter: () => void;
    onShowHidden: () => void;
    onNavigateUp: () => void;
    onLoadDirectory: (path: string) => void;
    onSelectPath: (path: string) => void;
    onEntryClick: (entry: RemoteFileEntry, e?: MouseEvent) => void;
    onDownload: (entry: RemoteFileEntry) => void;
    onCopyPath: (path: string) => void;
    onOpenRename: (entry: RemoteFileEntry) => void;
    onOpenDelete: (entry: RemoteFileEntry) => void;
  }

  let {
    isConnected,
    loading,
    errorMsg,
    selectedConnection,
    currentPath,
    filterQuery,
    debouncedFilterQuery,
    viewMode,
    filteredEntries,
    hiddenCount,
    canGoUp,
    selectedPath,
    copiedPath,
    downloadingPaths,
    onRetry,
    onConnect,
    onClearFilter,
    onShowHidden,
    onNavigateUp,
    onLoadDirectory,
    onSelectPath,
    onEntryClick,
    onDownload,
    onCopyPath,
    onOpenRename,
    onOpenDelete,
  }: Props = $props();

  // Windowed rendering for large directories (>100 entries) so 1,000+ file folders stay smooth.
  const WINDOW_THRESHOLD = 100;
  const LIST_ROW_ESTIMATE_PX = 38;
  const LIST_OVERSCAN = 16;
  const GRID_PAGE_SIZE = 120;

  let scrollHost = $state<HTMLDivElement | null>(null);
  let scrollTop = $state(0);
  let viewportHeight = $state(600);
  let gridRenderLimit = $state(GRID_PAGE_SIZE);

  $effect(() => {
    const el = scrollHost;
    if (!el) return;
    viewportHeight = el.clientHeight || 600;
    const ro = new ResizeObserver(() => {
      viewportHeight = el.clientHeight || 600;
    });
    ro.observe(el);
    return () => ro.disconnect();
  });

  $effect(() => {
    // Reset scroll/grid window when directory, filter, or layout changes.
    void currentPath;
    void debouncedFilterQuery;
    void viewMode;
    gridRenderLimit = GRID_PAGE_SIZE;
    if (scrollHost) scrollHost.scrollTop = 0;
    scrollTop = 0;
  });

  function handleBodyScroll(e: Event) {
    const el = e.currentTarget as HTMLDivElement;
    scrollTop = el.scrollTop;
    if (
      viewMode === "grid" &&
      filteredEntries.length > gridRenderLimit &&
      el.scrollTop + el.clientHeight >= el.scrollHeight - 400
    ) {
      gridRenderLimit = Math.min(filteredEntries.length, gridRenderLimit + GRID_PAGE_SIZE);
    }
  }

  const isWindowedList = $derived(viewMode === "list" && filteredEntries.length > WINDOW_THRESHOLD);
  const windowStart = $derived(
    isWindowedList ? Math.max(0, Math.floor(scrollTop / LIST_ROW_ESTIMATE_PX) - LIST_OVERSCAN) : 0,
  );
  const windowEnd = $derived(
    isWindowedList
      ? Math.min(
          filteredEntries.length,
          Math.ceil((scrollTop + viewportHeight) / LIST_ROW_ESTIMATE_PX) + LIST_OVERSCAN,
        )
      : filteredEntries.length,
  );
  const renderedListEntries = $derived(
    isWindowedList ? filteredEntries.slice(windowStart, windowEnd) : filteredEntries,
  );
  const renderedGridEntries = $derived(
    filteredEntries.length > WINDOW_THRESHOLD
      ? filteredEntries.slice(0, gridRenderLimit)
      : filteredEntries,
  );
</script>

{#snippet entryActions(entry: RemoteFileEntry)}
  {@const isDownloading = Boolean(downloadingPaths[entry.path])}
  <div class="row-actions shrink-0 {isDownloading ? '!opacity-100' : ''}">
    {#if !entry.is_dir}
      <button
        type="button"
        class="btn-icon btn-icon-sm"
        disabled={isDownloading}
        onclick={(e) => {
          e.stopPropagation();
          onDownload(entry);
        }}
        ondblclick={(e) => e.stopPropagation()}
        aria-label="Download {entry.name}"
        title={isDownloading ? `Downloading ${entry.name}…` : "Download"}
      >
        {#if isDownloading}
          <span class="spinner size-3"></span>
        {:else}
          <Download size={14} />
        {/if}
      </button>
    {/if}
    <button
      type="button"
      class="btn-icon btn-icon-sm"
      onclick={(e) => {
        e.stopPropagation();
        onCopyPath(entry.path);
      }}
      ondblclick={(e) => e.stopPropagation()}
      aria-label="Copy remote path"
      title="Copy remote path"
    >
      {#if copiedPath === entry.path}
        <Check size={14} class="text-success" />
      {:else}
        <Copy size={14} />
      {/if}
    </button>
    <button
      type="button"
      class="btn-icon btn-icon-sm"
      onclick={(e) => {
        e.stopPropagation();
        onOpenRename(entry);
      }}
      ondblclick={(e) => e.stopPropagation()}
      aria-label="Rename {entry.name}"
      title="Rename"
    >
      <Pencil size={14} />
    </button>
    <button
      type="button"
      class="btn-icon btn-icon-sm btn-icon-danger"
      onclick={(e) => {
        e.stopPropagation();
        onOpenDelete(entry);
      }}
      ondblclick={(e) => e.stopPropagation()}
      aria-label="Delete {entry.name}"
      title="Delete"
    >
      <Trash2 size={14} />
    </button>
  </div>
{/snippet}

<div class="view-body" bind:this={scrollHost} onscroll={handleBodyScroll}>
  {#if errorMsg}
    <div class="alert alert-error mb-3" role="alert">
      <div class="flex min-w-0 flex-1 flex-col gap-0.5">
        <span class="alert-title">
          {isConnected ? "Couldn't read this directory" : `Couldn't connect to ${selectedConnection?.name ?? "host"}`}
        </span>
        <span class="break-all font-mono">{errorMsg}</span>
      </div>
      <button
        type="button"
        class="btn btn-secondary btn-sm shrink-0"
        onclick={onRetry}
        disabled={loading}
      >
        Retry
      </button>
    </div>
  {/if}

  {#if loading && (viewMode === "list" || !isConnected)}
    <div class="table-wrap" role="status" aria-busy="true" aria-label="Loading directory">
      <table class="data-table table-fixed">
        <thead>
          <tr>
            <th>Name</th>
            <th class="w-[96px] text-right">Size</th>
            <th class="hidden w-[148px] md:table-cell">Modified</th>
            <th class="hidden w-[120px] sm:table-cell">Permissions</th>
            <th class="w-[128px]"><span class="sr-only">Actions</span></th>
          </tr>
        </thead>
        <tbody>
          {#each [62, 48, 70, 40, 55, 66, 44, 58] as w, i (i)}
            <tr>
              <td>
                <div class="flex items-center gap-2.5">
                  <div class="skeleton size-3.5 shrink-0"></div>
                  <div class="skeleton h-3" style="width: {w}%"></div>
                </div>
              </td>
              <td><div class="skeleton ml-auto h-3 w-10"></div></td>
              <td class="hidden md:table-cell"><div class="skeleton h-3 w-24"></div></td>
              <td class="hidden sm:table-cell"><div class="skeleton h-3 w-20"></div></td>
              <td></td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {:else if loading}
    <div class="grid grid-cols-[repeat(auto-fill,minmax(220px,1fr))] gap-2" aria-busy="true">
      {#each Array(9) as _, i (i)}
        <div class="card flex items-center gap-3 px-3 py-2.5">
          <div class="skeleton size-4 shrink-0"></div>
          <div class="flex flex-1 flex-col gap-1.5">
            <div class="skeleton h-3 w-3/4"></div>
            <div class="skeleton h-2.5 w-1/2"></div>
          </div>
        </div>
      {/each}
    </div>
  {:else if errorMsg}
    <!-- The alert above is the whole state; a stale listing would mislead. -->
  {:else if !isConnected}
    <div class="empty-state h-full">
      <div class="empty-state-icon"><HardDrive size={18} /></div>
      {#if selectedConnection}
        <div class="empty-state-title">Connect to {selectedConnection.name} to browse its files.</div>
        <div class="empty-state-action">
          <button type="button" class="btn btn-secondary" onclick={onConnect}>
            Connect to {selectedConnection.name}
          </button>
        </div>
      {:else}
        <div class="empty-state-title">Add a host first, then come back to browse its files.</div>
      {/if}
    </div>
  {:else if filteredEntries.length === 0}
    <div class="empty-state h-full">
      <div class="empty-state-icon"><Folder size={18} /></div>
      {#if filterQuery.trim()}
        <div class="empty-state-title">No files in {currentPath} match “{filterQuery.trim()}”.</div>
        <div class="empty-state-action">
          <button type="button" class="btn btn-secondary" onclick={onClearFilter}>Clear filter</button>
        </div>
      {:else if hiddenCount > 0}
        <div class="empty-state-title">Only hidden files here ({hiddenCount}).</div>
        <div class="empty-state-action">
          <button type="button" class="btn btn-secondary" onclick={onShowHidden}>Show hidden files</button>
        </div>
      {:else}
        <div class="empty-state-title">This folder is empty.</div>
        {#if canGoUp}
          <div class="empty-state-action">
            <button type="button" class="btn btn-secondary" onclick={onNavigateUp}>
              <ArrowUp size={14} />
              Parent directory
            </button>
          </div>
        {/if}
      {/if}
    </div>
  {:else if viewMode === "list"}
    <div class="table-wrap">
      <table class="data-table table-fixed">
        <thead>
          <tr>
            <th>Name</th>
            <th class="w-[96px] text-right">Size</th>
            <th class="hidden w-[148px] md:table-cell">Modified</th>
            <th class="hidden w-[120px] sm:table-cell">Permissions</th>
            <th class="w-[128px]"><span class="sr-only">Actions</span></th>
          </tr>
        </thead>
        <tbody>
          {#if isWindowedList && windowStart > 0}
            <tr aria-hidden="true" style="height: {windowStart * LIST_ROW_ESTIMATE_PX}px">
              <td colspan="5" class="p-0 border-0"></td>
            </tr>
          {/if}
          {#each renderedListEntries as entry (entry.path)}
            {@const Icon = getFileIcon(entry)}
            {@const selected = selectedPath === entry.path}
            <tr
              class="cursor-default"
              class:is-selected={selected}
              data-selected={selected ? "true" : undefined}
              onclick={() => onSelectPath(entry.path)}
              ondblclick={() => entry.is_dir && onLoadDirectory(entry.path)}
            >
              <td>
                <button
                  type="button"
                  class="flex w-full min-w-0 cursor-pointer items-center gap-2.5 text-left"
                  onclick={(e) => onEntryClick(entry, e)}
                  ondblclick={(e) => e.stopPropagation()}
                  title={entry.is_dir ? `Open ${entry.name}` : entry.name}
                >
                  <Icon size={14} class="shrink-0 {entry.is_dir ? 'text-secondary' : 'text-muted'}" />
                  <span class="truncate {entry.is_dir ? 'font-medium text-primary' : 'text-primary'}">{entry.name}</span>
                </button>
              </td>
              <td class="text-right font-mono text-xs tabular-nums {entry.is_dir ? 'text-muted' : 'text-secondary'}">
                {entry.is_dir ? "—" : formatBytes(entry.size)}
              </td>
              <td class="hidden truncate text-xs text-muted tabular-nums md:table-cell">{entry.modified || "—"}</td>
              <td class="hidden truncate font-mono text-xs text-muted sm:table-cell">{entry.permissions || "—"}</td>
              <td>{@render entryActions(entry)}</td>
            </tr>
          {/each}
          {#if isWindowedList && windowEnd < filteredEntries.length}
            <tr aria-hidden="true" style="height: {(filteredEntries.length - windowEnd) * LIST_ROW_ESTIMATE_PX}px">
              <td colspan="5" class="p-0 border-0"></td>
            </tr>
          {/if}
        </tbody>
      </table>
    </div>
  {:else}
    <div class="grid grid-cols-[repeat(auto-fill,minmax(220px,1fr))] gap-2">
      {#each renderedGridEntries as entry (entry.path)}
        {@const Icon = getFileIcon(entry)}
        {@const selected = selectedPath === entry.path}
        <div
          class="card card-interactive group flex min-w-0 items-center gap-1 py-2 pl-3 pr-1.5 {selected ? 'card-selected' : ''}"
        >
          <button
            type="button"
            class="flex min-w-0 flex-1 cursor-pointer items-center gap-2.5 text-left"
            onclick={(e) => onEntryClick(entry, e)}
            ondblclick={(e) => e.stopPropagation()}
            title={entry.is_dir ? `Open ${entry.name}` : entry.name}
          >
            <Icon size={16} class="shrink-0 {entry.is_dir ? 'text-secondary' : 'text-muted'}" />
            <span class="flex min-w-0 flex-col">
              <span class="truncate text-sm text-primary {entry.is_dir ? 'font-medium' : ''}">{entry.name}</span>
              <span class="truncate font-mono text-2xs text-muted">
                {entry.is_dir ? "Folder" : formatBytes(entry.size)} · {entry.permissions || "—"}
              </span>
            </span>
          </button>
          {@render entryActions(entry)}
        </div>
      {/each}
    </div>
  {/if}
</div>
