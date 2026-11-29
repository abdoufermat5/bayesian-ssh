<script lang="ts">
  import {
    ArrowUp,
    ChevronRight,
    Eye,
    EyeOff,
    FolderPlus,
    LayoutGrid,
    List,
    Pencil,
    RefreshCw,
    Search,
    Upload,
    X,
  } from "lucide-svelte";
  import { QUICK_BOOKMARKS, type PathCrumb } from "./sftpUtils";

  interface Props {
    currentPath: string;
    pathBreadcrumbs: PathCrumb[];
    canGoUp: boolean;
    loading: boolean;
    hasConnection: boolean;
    hiddenCount: number;
    editingPath: boolean;
    pathInput: string;
    filterQuery: string;
    showHidden: boolean;
    viewMode: "list" | "grid";
    onNavigateUp: () => void;
    onLoadDirectory: (path: string) => void;
    onStartEditingPath: () => void;
    onGoToPath: () => void;
    onOpenNewFolder: () => void;
    onOpenUpload: () => void;
  }

  let {
    currentPath,
    pathBreadcrumbs,
    canGoUp,
    loading,
    hasConnection,
    hiddenCount,
    editingPath = $bindable(),
    pathInput = $bindable(),
    filterQuery = $bindable(),
    showHidden = $bindable(),
    viewMode = $bindable(),
    onNavigateUp,
    onLoadDirectory,
    onStartEditingPath,
    onGoToPath,
    onOpenNewFolder,
    onOpenUpload,
  }: Props = $props();

  function focusOnMount(node: HTMLInputElement) {
    node.focus();
    node.select();
  }
</script>

<div class="view-toolbar pt-3 pb-2">
  <button
    type="button"
    class="btn-icon"
    onclick={onNavigateUp}
    disabled={!canGoUp || loading}
    aria-label="Parent directory"
    title="Parent directory"
  >
    <ArrowUp size={14} />
  </button>

  {#if editingPath}
    <form
      class="flex min-w-[200px] flex-1 items-center gap-1"
      onsubmit={(event) => {
        event.preventDefault();
        onGoToPath();
      }}
    >
      <input
        type="text"
        class="input input-mono"
        bind:value={pathInput}
        aria-label="Remote path"
        spellcheck="false"
        autocomplete="off"
        use:focusOnMount
        onkeydown={(e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            editingPath = false;
          }
        }}
      />
      <button
        type="button"
        class="btn-icon shrink-0"
        onclick={() => (editingPath = false)}
        aria-label="Cancel path edit"
        title="Cancel"
      >
        <X size={14} />
      </button>
    </form>
  {:else}
    <div
      class="flex h-8 min-w-[200px] flex-1 items-center gap-0.5 rounded-md border border-border-control bg-surface-input pl-1 pr-0.5 transition-colors duration-fast hover:border-border-strong"
    >
      <nav class="flex min-w-0 flex-1 items-center gap-0.5 overflow-x-auto scrollbar-none" aria-label="Path">
        {#each pathBreadcrumbs as crumb, i (crumb.path)}
          {#if i > 0}
            <ChevronRight size={14} class="shrink-0 text-faint" />
          {/if}
          <button
            type="button"
            class="h-6 shrink-0 cursor-pointer whitespace-nowrap rounded-sm px-1.5 font-mono text-xs transition-colors hover:bg-surface-hover hover:text-primary {i === pathBreadcrumbs.length - 1 ? 'text-primary' : 'text-muted'}"
            aria-current={i === pathBreadcrumbs.length - 1 ? "location" : undefined}
            onclick={() => onLoadDirectory(crumb.path)}
          >
            {crumb.label}
          </button>
        {/each}
      </nav>
      <button
        type="button"
        class="btn-icon btn-icon-sm"
        onclick={onStartEditingPath}
        aria-label="Edit path"
        title="Type a path"
      >
        <Pencil size={14} />
      </button>
    </div>
  {/if}

  <button
    type="button"
    class="btn-icon"
    onclick={() => onLoadDirectory(currentPath)}
    disabled={loading}
    aria-label="Refresh"
    title="Refresh"
  >
    <RefreshCw size={14} class={loading ? "animate-spin" : ""} />
  </button>

  <button
    type="button"
    class="btn btn-secondary btn-sm shrink-0"
    disabled={!hasConnection || loading}
    title="Create a new folder in {currentPath}"
    onclick={onOpenNewFolder}
  >
    <FolderPlus size={14} />
    New folder
  </button>

  <button
    type="button"
    class="btn btn-secondary btn-sm shrink-0"
    disabled={!hasConnection}
    title="Upload files to this host"
    onclick={onOpenUpload}
  >
    <Upload size={14} />
    Upload
  </button>

  <label class="search-box w-44 shrink-0">
    <Search size={14} class="shrink-0" />
    <input
      type="text"
      placeholder="Filter files"
      bind:value={filterQuery}
      spellcheck="false"
      autocomplete="off"
    />
    {#if filterQuery}
      <button
        type="button"
        class="btn-icon btn-icon-sm -mr-1"
        onclick={() => (filterQuery = "")}
        aria-label="Clear filter"
      >
        <X size={14} />
      </button>
    {/if}
  </label>

  <button
    type="button"
    class="btn btn-ghost btn-sm shrink-0"
    onclick={() => (showHidden = !showHidden)}
    aria-pressed={showHidden}
    title={showHidden ? "Hide dotfiles" : "Show dotfiles"}
  >
    {#if showHidden}<Eye size={14} />{:else}<EyeOff size={14} />{/if}
    Hidden files
    {#if !showHidden && hiddenCount > 0}<span class="count">{hiddenCount}</span>{/if}
  </button>

  <div class="segmented shrink-0" role="group" aria-label="Layout">
    <button
      type="button"
      class="segmented-item {viewMode === 'list' ? 'segmented-item-active' : ''}"
      onclick={() => (viewMode = "list")}
      aria-pressed={viewMode === "list"}
      aria-label="List layout"
      title="List"
    >
      <List size={14} />
    </button>
    <button
      type="button"
      class="segmented-item {viewMode === 'grid' ? 'segmented-item-active' : ''}"
      onclick={() => (viewMode = "grid")}
      aria-pressed={viewMode === "grid"}
      aria-label="Grid layout"
      title="Grid"
    >
      <LayoutGrid size={14} />
    </button>
  </div>
</div>

<div
  class="flex shrink-0 items-center gap-1 overflow-x-auto px-6 pb-2.5 scrollbar-none"
  role="group"
  aria-label="Go to"
>
  {#each QUICK_BOOKMARKS as bm (bm.path)}
    {@const active = currentPath === bm.path}
    <button
      type="button"
      class="inline-flex h-6 shrink-0 cursor-pointer items-center rounded-sm px-2 font-mono text-2xs transition-colors duration-fast {active
        ? 'bg-surface-active font-medium text-primary'
        : 'text-muted hover:bg-surface-hover hover:text-primary'}"
      onclick={() => onLoadDirectory(bm.path)}
      aria-current={active ? "location" : undefined}
      title="{bm.label} ({bm.path})"
    >
      {bm.path}
    </button>
  {/each}
</div>
