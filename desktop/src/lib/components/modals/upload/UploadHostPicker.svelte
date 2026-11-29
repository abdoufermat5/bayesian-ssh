<script lang="ts">
  import { Search } from "lucide-svelte";
  import type { Connection } from "$lib/types";

  interface Props {
    totalConnections: number;
    selectedCount: number;
    filteredConnections: Connection[];
    selectedIds: { has(id: string): boolean };
    prodIds: Set<string>;
    allTags: string[];
    visibleTags: string[];
    hiddenTagCount: number;
    maxVisibleTags: number;
    running: boolean;
    hostFilter: string;
    tagFilter: string | null;
    showAllTags: boolean;
    onToggleSelect: (id: string) => void;
    onSelectAll: () => void;
    onSelectNone: () => void;
    onSelectInvert: () => void;
    onSelectProdOnly: () => void;
    onSelectNonProd: () => void;
  }

  let {
    totalConnections,
    selectedCount,
    filteredConnections,
    selectedIds,
    prodIds,
    allTags,
    visibleTags,
    hiddenTagCount,
    maxVisibleTags,
    running,
    hostFilter = $bindable(),
    tagFilter = $bindable(),
    showAllTags = $bindable(),
    onToggleSelect,
    onSelectAll,
    onSelectNone,
    onSelectInvert,
    onSelectProdOnly,
    onSelectNonProd,
  }: Props = $props();
</script>

<!-- Host picker -->
<aside class="flex w-72 shrink-0 flex-col border-r border-border">
  <div class="flex flex-col gap-2 px-4 pb-2 pt-4">
    <div class="flex items-center justify-between">
      <span class="section-label">Hosts</span>
      <span class="text-xs tabular-nums text-muted"
        >{selectedCount} of {totalConnections} selected</span
      >
    </div>
    <label class="search-box">
      <Search size={14} class="shrink-0" />
      <input type="text" bind:value={hostFilter} placeholder="Filter hosts" aria-label="Filter hosts" />
    </label>
    {#if allTags.length > 0}
      <div class="flex flex-wrap gap-1">
        {#each visibleTags as tag (tag)}
          <button
            type="button"
            class="chip h-6 px-2 {tagFilter === tag ? 'chip-active' : ''}"
            aria-pressed={tagFilter === tag}
            onclick={() => (tagFilter = tagFilter === tag ? null : tag)}
          >
            {tag}
          </button>
        {/each}
        {#if hiddenTagCount > 0}
          <button
            type="button"
            class="chip h-6 px-2 text-muted"
            aria-label="Show {hiddenTagCount} more tags"
            onclick={() => (showAllTags = true)}
          >
            +{hiddenTagCount}
          </button>
        {:else if showAllTags && allTags.length > maxVisibleTags}
          <button
            type="button"
            class="chip h-6 px-2 text-muted"
            onclick={() => (showAllTags = false)}
          >
            Less
          </button>
        {/if}
      </div>
    {/if}
    <div class="-mx-1 flex items-center gap-0.5">
      <button type="button" class="btn btn-ghost btn-sm px-1.5" onclick={onSelectAll}>All</button>
      <button type="button" class="btn btn-ghost btn-sm px-1.5" onclick={onSelectNone}>None</button>
      <button type="button" class="btn btn-ghost btn-sm px-1.5" onclick={onSelectInvert}>Invert</button>
      <span class="mx-1 h-4 w-px bg-border"></span>
      <button type="button" class="btn btn-ghost btn-sm px-1.5" onclick={onSelectProdOnly}>
        Prod
      </button>
      <button type="button" class="btn btn-ghost btn-sm px-1.5" onclick={onSelectNonProd}>
        Non-prod
      </button>
    </div>
  </div>

  <div class="min-h-0 flex-1 overflow-y-auto border-t border-border-subtle px-2 py-1.5">
    {#each filteredConnections as conn (conn.id)}
      <label
        class="flex h-11 items-center gap-2.5 rounded-md px-2 transition-colors duration-fast {running
          ? 'cursor-not-allowed text-disabled-fg'
          : 'cursor-pointer hover:bg-surface-hover'}"
      >
        <input
          type="checkbox"
          class="checkbox"
          checked={selectedIds.has(conn.id)}
          disabled={running}
          onchange={() => onToggleSelect(conn.id)}
        />
        <span class="flex min-w-0 flex-1 flex-col">
          <span class="truncate text-sm {running ? 'text-disabled-fg' : 'text-primary'}">{conn.name}</span>
          <span class="truncate font-mono text-xs {running ? 'text-disabled-fg' : 'text-muted'}">{conn.user}@{conn.host}</span>
        </span>
        {#if prodIds.has(conn.id)}
          <span class="badge badge-warning">prod</span>
        {/if}
      </label>
    {:else}
      <p class="m-0 px-2 py-8 text-center text-xs text-muted">No hosts match the filter.</p>
    {/each}
  </div>
</aside>
