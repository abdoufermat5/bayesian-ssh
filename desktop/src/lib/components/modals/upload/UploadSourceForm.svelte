<script lang="ts">
  import { File, FolderPlus, RefreshCw, Trash2, TriangleAlert, Upload } from "lucide-svelte";

  interface Props {
    sources: string[];
    dragging: boolean;
    remoteDir: string;
    running: boolean;
    hasRun: boolean;
    hasProductionTarget: boolean;
    selectedCount: number;
    onDomDrop: (e: DragEvent) => void;
    onRemoveSource: (path: string) => void;
    onPickFiles: () => void;
    onPickFolder: () => void;
    onResetResults: () => void;
    onStartUpload: () => void;
  }

  let {
    sources,
    dragging = $bindable(),
    remoteDir = $bindable(),
    running,
    hasRun,
    hasProductionTarget,
    selectedCount,
    onDomDrop,
    onRemoveSource,
    onPickFiles,
    onPickFolder,
    onResetResults,
    onStartUpload,
  }: Props = $props();
</script>

<div class="flex shrink-0 flex-col gap-3 border-b border-border p-4">
  <div class="field">
    <div class="flex items-center justify-between">
      <span class="field-label">Files &amp; folders</span>
      <span class="text-xs tabular-nums text-muted">{sources.length} selected</span>
    </div>
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div
      class="rounded-md border border-dashed px-3 py-2.5 transition-colors duration-fast {dragging
        ? 'border-accent bg-accent-muted'
        : 'border-border'}"
      ondragover={(e) => {
        e.preventDefault();
        dragging = true;
      }}
      ondragleave={() => (dragging = false)}
      ondrop={onDomDrop}
    >
      {#if sources.length === 0}
        <p class="m-0 py-2 text-center text-xs text-muted">
          Drag files here, or use the buttons below.
        </p>
      {:else}
        <ul class="m-0 flex max-h-48 flex-col gap-1 overflow-y-auto p-0">
          {#each sources as path (path)}
            <li class="flex items-center gap-2">
              <File size={14} class="shrink-0 text-muted" />
              <span class="min-w-0 flex-1 truncate font-mono text-xs" title={path}>{path}</span>
              <button
                type="button"
                class="btn-icon btn-icon-sm"
                aria-label="Remove {path}"
                title="Remove"
                disabled={running}
                onclick={() => onRemoveSource(path)}
              >
                <Trash2 size={14} />
              </button>
            </li>
          {/each}
        </ul>
      {/if}
    </div>
    <div class="flex items-center gap-1.5">
      <button type="button" class="btn btn-secondary btn-sm" disabled={running} onclick={onPickFiles}>
        <Upload size={14} />
        Add files
      </button>
      <button type="button" class="btn btn-secondary btn-sm" disabled={running} onclick={onPickFolder}>
        <FolderPlus size={14} />
        Add folder
      </button>
    </div>
  </div>

  <div class="field">
    <label class="field-label" for="upload-remote-dir">Destination directory</label>
    <input
      id="upload-remote-dir"
      type="text"
      class="input input-mono"
      spellcheck="false"
      autocomplete="off"
      bind:value={remoteDir}
      disabled={running}
      placeholder="/var/www"
    />
    <span class="field-hint">Every file is copied into this directory on each host.</span>
  </div>

  {#if hasProductionTarget}
    <div class="alert alert-warning">
      <TriangleAlert size={14} class="mt-0.5 shrink-0" />
      <span>
        <span class="alert-title">Production hosts selected.</span>
        Files are copied for real on production.
      </span>
    </div>
  {/if}

  <div class="flex items-center gap-2">
    {#if hasRun && !running}
      <button type="button" class="btn btn-ghost btn-sm" onclick={onResetResults}>
        <RefreshCw size={14} />
        Reset
      </button>
    {/if}
    <button
      type="button"
      class="btn btn-primary ml-auto"
      onclick={onStartUpload}
      disabled={running || sources.length === 0 || selectedCount === 0}
    >
      {#if running}
        <span class="spinner size-3"></span>
        Uploading…
      {:else}
        <Upload size={14} />
        Upload to {selectedCount} host{selectedCount === 1 ? "" : "s"}
      {/if}
    </button>
  </div>
</div>
