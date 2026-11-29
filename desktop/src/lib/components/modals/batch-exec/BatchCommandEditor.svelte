<script lang="ts">
  import { BookOpen, Play, Plus, Search, TriangleAlert } from "lucide-svelte";
  import type { SnippetItem } from "$lib/types";
  import { MOD } from "$lib/shortcuts";
  import {
    getSnippetsState,
    loadSnippets,
    rankSnippets,
    snippetRiskMeta,
  } from "$lib/stores/snippets.svelte";
  import type { CommandTemplate } from "./batchTypes";

  interface Props {
    command: string;
    dryRun: boolean;
    timeoutSecs: number;
    running: boolean;
    selectedCount: number;
    hasProductionTarget: boolean;
    templates: CommandTemplate[];
    showSnippetPicker: boolean;
    snippetPickerQuery: string;
    onSelectSnippet: (snippet: SnippetItem) => void;
    onSaveAsTemplate: () => void;
    onExecute: () => void;
  }

  let {
    command = $bindable(),
    dryRun = $bindable(),
    timeoutSecs = $bindable(),
    running,
    selectedCount,
    hasProductionTarget,
    templates,
    showSnippetPicker = $bindable(),
    snippetPickerQuery = $bindable(),
    onSelectSnippet,
    onSaveAsTemplate,
    onExecute,
  }: Props = $props();

  const snippetsState = getSnippetsState();
  const rankedSnippets = $derived(rankSnippets(snippetPickerQuery, snippetsState.items));
</script>

<div class="flex shrink-0 flex-col gap-3 border-b border-border p-4">
  {#if hasProductionTarget && !dryRun}
    <div class="alert alert-warning">
      <TriangleAlert size={14} class="mt-0.5 shrink-0" />
      <span>
        <span class="alert-title">Production hosts selected.</span>
        Dry run is off, so the command runs for real on production.
      </span>
    </div>
  {/if}

  <div class="field">
    <div class="flex items-center justify-between gap-2">
      <label class="field-label" for="exec-command-input">Command</label>
      <div class="flex items-center gap-2">
        <div class="relative">
          <button
            type="button"
            class="btn btn-secondary btn-sm"
            aria-expanded={showSnippetPicker}
            onclick={() => {
              showSnippetPicker = !showSnippetPicker;
              if (showSnippetPicker && !snippetsState.loaded) {
                void loadSnippets().catch(() => {});
              }
            }}
          >
            <BookOpen size={13} />
            Pick snippet
          </button>
          {#if showSnippetPicker}
            <div
              class="popover absolute right-0 top-full z-40 mt-1 flex w-80 flex-col gap-2 p-2.5 shadow-lg"
              role="region"
              aria-label="Saved snippets picker"
            >
              <label class="search-box h-7">
                <Search size={13} class="shrink-0" />
                <input
                  type="text"
                  bind:value={snippetPickerQuery}
                  placeholder="Search saved snippets…"
                  aria-label="Search saved snippets"
                />
              </label>
              <div class="max-h-56 overflow-y-auto">
                {#each rankedSnippets.slice(0, 15) as snippet (snippet.id)}
                  {@const meta = snippetRiskMeta(snippet.risk)}
                  <button
                    type="button"
                    class="flex w-full cursor-pointer flex-col gap-0.5 rounded-md px-2 py-1.5 text-left transition-colors duration-fast hover:bg-surface-hover"
                    onclick={() => {
                      showSnippetPicker = false;
                      onSelectSnippet(snippet);
                    }}
                  >
                    <span class="flex items-center justify-between gap-2">
                      <span class="truncate text-xs font-medium text-primary">{snippet.name}</span>
                      <span class="badge badge-mono {meta.badgeClass}">{meta.label}</span>
                    </span>
                    <span class="truncate font-mono text-2xs text-muted">{snippet.body}</span>
                  </button>
                {:else}
                  <p class="m-0 px-2 py-4 text-center text-xs text-muted">
                    {snippetsState.items.length === 0 ? "No saved snippets yet." : "No matching snippets."}
                  </p>
                {/each}
              </div>
            </div>
          {/if}
        </div>
        <span class="flex items-center gap-1 text-xs text-muted">
          <kbd class="kbd">{MOD}</kbd><kbd class="kbd">↵</kbd> to run
        </span>
      </div>
    </div>
    <textarea
      id="exec-command-input"
      class="input input-mono resize-y"
      rows="3"
      spellcheck="false"
      bind:value={command}
      placeholder="e.g. uptime, systemctl status nginx, df -h"
    ></textarea>
  </div>

  <div class="flex flex-wrap items-center gap-1.5">
    {#each templates.slice(0, 8) as tmpl (tmpl.id)}
      <button
        type="button"
        class="btn btn-sm {command === tmpl.command ? 'btn-secondary' : 'btn-ghost'}"
        title={tmpl.command}
        onclick={() => (command = tmpl.command)}
      >
        {tmpl.name}
      </button>
    {/each}
    <button
      type="button"
      class="link ml-auto flex items-center gap-1 text-xs"
      disabled={!command.trim()}
      onclick={onSaveAsTemplate}
    >
      <Plus size={14} />
      Save as template
    </button>
  </div>

  <div class="flex items-center gap-4">
    <label class="flex cursor-pointer items-center gap-2 text-sm text-secondary">
      <input type="checkbox" class="switch" bind:checked={dryRun} />
      Dry run
    </label>
    <label class="flex items-center gap-2 text-sm text-secondary">
      Timeout
      <input
        type="number"
        min="1"
        max="300"
        class="input input-mono h-7 w-16 text-center"
        bind:value={timeoutSecs}
        aria-label="Timeout in seconds"
      />
      <span class="text-xs text-muted">s</span>
    </label>
    <button
      type="button"
      class="btn ml-auto {dryRun || !hasProductionTarget ? 'btn-primary' : 'btn-danger'}"
      onclick={onExecute}
      disabled={running || selectedCount === 0}
    >
      {#if running}
        <span class="spinner"></span>
        Running on {selectedCount}…
      {:else}
        <Play size={14} />
        {dryRun ? "Preview" : "Run"} on {selectedCount} host{selectedCount === 1 ? "" : "s"}
      {/if}
    </button>
  </div>
</div>
