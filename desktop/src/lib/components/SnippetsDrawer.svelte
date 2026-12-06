<script lang="ts">
  import { untrack } from "svelte";
  import {
    BookOpen,
    Pencil,
    Play,
    Plus,
    Search,
    Terminal,
    Trash2,
    TriangleAlert,
    X,
  } from "lucide-svelte";
  import { notify } from "$lib/stores/notifications.svelte";
  import {
    deleteSnippet,
    extractPlaceholderNames,
    getSnippetsState,
    loadSnippets,
    rankSnippets,
    recordSnippetUse,
    saveSnippet,
    snippetHasParams,
    snippetRiskMeta,
  } from "$lib/stores/snippets.svelte";
  import type { SnippetItem, SnippetParam, SnippetRisk } from "$lib/types";
  import ModalShell from "$lib/components/ui/ModalShell.svelte";

  interface Props {
    open: boolean;
    hasActiveTerminal: boolean;
    fleetHostCount: number;
    onClose: () => void;
    onInsertDirect: (command: string, sendNewline: boolean) => void | Promise<void>;
    onRunSnippet: (snippet: SnippetItem, mode: "terminal" | "fleet") => void;
  }

  let {
    open,
    hasActiveTerminal,
    fleetHostCount,
    onClose,
    onInsertDirect,
    onRunSnippet,
  }: Props = $props();

  const snippetsState = getSnippetsState();

  let searchQuery = $state("");
  let riskFilter = $state<"all" | SnippetRisk>("all");
  let sendReadonlyNewline = $state(false);

  // Create/Edit form state
  let editingMode = $state<"none" | "create" | "edit">("none");
  let editingId = $state<string | null>(null);
  let formName = $state("");
  let formDescription = $state("");
  let formBody = $state("");
  let formRisk = $state<SnippetRisk>("readonly");
  let formTags = $state("");
  let formParams = $state<
    Array<{
      name: string;
      description: string;
      default: string;
      required: boolean;
      choicesText: string;
      raw: boolean;
    }>
  >([]);
  let formError = $state<string | null>(null);
  let saving = $state(false);
  let deleteTarget = $state<SnippetItem | null>(null);

  $effect(() => {
    if (open) {
      untrack(() => {
        if (!snippetsState.loaded && !snippetsState.loading) {
          void loadSnippets().catch((err) => notify(`Failed to load snippets: ${err}`, "error"));
        }
      });
    }
  });

  const rankedSnippets = $derived.by(() => {
    const ranked = rankSnippets(searchQuery, snippetsState.items);
    if (riskFilter === "all") return ranked;
    return ranked.filter((s) => s.risk === riskFilter);
  });

  function openCreateForm() {
    editingMode = "create";
    editingId = null;
    formName = "";
    formDescription = "";
    formBody = "";
    formRisk = "readonly";
    formTags = "";
    formParams = [];
    formError = null;
  }

  function openEditForm(snippet: SnippetItem) {
    editingMode = "edit";
    editingId = snippet.id;
    formName = snippet.name;
    formDescription = snippet.description ?? "";
    formBody = snippet.body;
    formRisk = snippet.risk;
    formTags = snippet.tags.join(", ");
    formParams = snippet.params.map((p) => ({
      name: p.name,
      description: p.description ?? "",
      default: p.default ?? "",
      required: p.required,
      choicesText: p.choices.join(", "),
      raw: p.raw,
    }));
    formError = null;
  }

  function cancelForm() {
    editingMode = "none";
    editingId = null;
    formError = null;
  }

  function syncParamsFromBody() {
    const names = extractPlaceholderNames(formBody);
    const existing = new Map(formParams.map((p) => [p.name, p]));
    formParams = names.map(
      (name) =>
        existing.get(name) ?? {
          name,
          description: "",
          default: "",
          required: true,
          choicesText: "",
          raw: false,
        },
    );
  }

  function addManualParam() {
    formParams = [
      ...formParams,
      {
        name: "",
        description: "",
        default: "",
        required: true,
        choicesText: "",
        raw: false,
      },
    ];
  }

  function removeFormParam(idx: number) {
    formParams = formParams.filter((_, i) => i !== idx);
  }

  async function handleSaveForm(e: SubmitEvent) {
    e.preventDefault();
    formError = null;
    const trimmedName = formName.trim();
    const trimmedBody = formBody.trim();
    if (!trimmedName) {
      formError = "Snippet name is required.";
      return;
    }
    if (!trimmedBody) {
      formError = "Command body is required.";
      return;
    }

    // Auto-include any {{placeholders}} not yet explicitly listed in formParams.
    const existingNames = new Set(formParams.map((p) => p.name.trim()).filter(Boolean));
    const params: SnippetParam[] = formParams
      .filter((p) => p.name.trim() !== "")
      .map((p) => ({
        name: p.name.trim(),
        description: p.description.trim() || null,
        default: p.default.trim() || null,
        required: p.required,
        choices: p.choicesText
          .split(",")
          .map((c) => c.trim())
          .filter(Boolean),
        raw: p.raw,
      }));

    for (const detected of extractPlaceholderNames(trimmedBody)) {
      if (!existingNames.has(detected)) {
        params.push({
          name: detected,
          description: null,
          default: null,
          required: true,
          choices: [],
          raw: false,
        });
      }
    }

    const tags = formTags
      .split(",")
      .map((t) => t.trim())
      .filter(Boolean);

    saving = true;
    try {
      const saved = await saveSnippet({
        id: editingId,
        name: trimmedName,
        description: formDescription.trim() || null,
        body: trimmedBody,
        params,
        tags,
        risk: formRisk,
      });
      notify(
        editingMode === "edit" ? `Updated snippet "${saved.name}"` : `Saved snippet "${saved.name}"`,
        "success",
      );
      editingMode = "none";
      editingId = null;
    } catch (err) {
      formError = String(err);
    } finally {
      saving = false;
    }
  }

  async function confirmDeleteSnippet() {
    if (!deleteTarget) return;
    const target = deleteTarget;
    deleteTarget = null;
    try {
      await deleteSnippet(target.id);
      notify(`Deleted snippet "${target.name}"`, "info");
    } catch (err) {
      notify(`Delete failed: ${err}`, "error");
    }
  }

  async function handleInsertAction(snippet: SnippetItem) {
    if (!hasActiveTerminal) {
      notify("Open a terminal session first, or use Run on fleet.", "info");
      return;
    }
    if (snippetHasParams(snippet) || snippet.risk === "destructive") {
      onRunSnippet(snippet, "terminal");
      return;
    }
    const shouldSendNewline = snippet.risk === "readonly" && sendReadonlyNewline;
    const stripped = snippet.body.replace(/[\r\n]+$/, "");
    if (!shouldSendNewline && /[\r\n]/.test(stripped)) { onRunSnippet(snippet, "terminal"); return; }
    await onInsertDirect(shouldSendNewline ? snippet.body : stripped, shouldSendNewline);
    await recordSnippetUse(snippet.id).catch(() => {});
  }
</script>

{#if open}
  <aside
    class="flex h-full w-96 shrink-0 flex-col border-l border-border bg-surface"
    aria-label="Snippets drawer"
    data-testid="snippets-drawer"
  >
    <header class="flex h-11 shrink-0 items-center justify-between gap-2 border-b border-border px-3">
      <div class="flex min-w-0 items-center gap-2">
        <BookOpen size={15} class="shrink-0 text-accent" aria-hidden="true" />
        <h2 class="m-0 truncate text-sm font-semibold text-primary">Snippets</h2>
        <span class="count">{snippetsState.items.length}</span>
      </div>
      <div class="flex shrink-0 items-center gap-1">
        {#if editingMode === "none"}
          <button
            type="button"
            class="btn btn-secondary btn-sm"
            onclick={openCreateForm}
          >
            <Plus size={13} />
            New snippet
          </button>
        {/if}
        <button
          type="button"
          class="btn-icon btn-icon-sm"
          aria-label="Close snippets drawer"
          title="Close snippets drawer"
          onclick={onClose}
        >
          <X size={14} />
        </button>
      </div>
    </header>

    {#if editingMode !== "none"}
      <form
        class="flex min-h-0 flex-1 flex-col overflow-hidden"
        onsubmit={handleSaveForm}
      >
        <div class="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto p-3">
          <div class="flex items-center justify-between">
            <span class="section-label">
              {editingMode === "edit" ? "Edit snippet" : "New snippet"}
            </span>
            <button type="button" class="btn btn-ghost btn-sm" onclick={cancelForm}>
              Back to list
            </button>
          </div>

          {#if formError}
            <div class="alert alert-error" role="alert">
              <TriangleAlert size={14} class="mt-0.5 shrink-0" />
              <span>{formError}</span>
            </div>
          {/if}

          <div class="field">
            <label class="field-label" for="snippet-form-name">Name</label>
            <input
              id="snippet-form-name"
              type="text"
              class="input"
              placeholder="e.g. restart-service"
              bind:value={formName}
              required
            />
          </div>

          <div class="field">
            <label class="field-label" for="snippet-form-description">Description</label>
            <input
              id="snippet-form-description"
              type="text"
              class="input"
              placeholder="What does this snippet do?"
              bind:value={formDescription}
            />
          </div>

          <div class="grid grid-cols-2 gap-2">
            <div class="field">
              <label class="field-label" for="snippet-form-risk">Risk level</label>
              <select id="snippet-form-risk" class="input" bind:value={formRisk}>
                <option value="readonly">readonly</option>
                <option value="mutating">mutating</option>
                <option value="destructive">destructive</option>
              </select>
            </div>
            <div class="field">
              <label class="field-label" for="snippet-form-tags">Tags</label>
              <input
                id="snippet-form-tags"
                type="text"
                class="input"
                placeholder="systemd, ops"
                bind:value={formTags}
              />
            </div>
          </div>

          <div class="field">
            <div class="flex items-center justify-between">
              <label class="field-label" for="snippet-form-body">Command template</label>
              <button
                type="button"
                class="link text-xs"
                onclick={syncParamsFromBody}
              >
                Detect {"{{params}}"}
              </button>
            </div>
            <textarea
              id="snippet-form-body"
              class="input input-mono resize-y"
              rows="4"
              spellcheck="false"
              placeholder={"systemctl status {{service}}"}
              bind:value={formBody}
              required
            ></textarea>
            <span class="field-hint">
              Use <code class="font-mono">{"{{param}}"}</code> placeholders. Values are POSIX single-quoted by default.
            </span>
          </div>

          <div class="flex flex-col gap-2 border-t border-border-subtle pt-3">
            <div class="flex items-center justify-between">
              <span class="section-label">Parameters ({formParams.length})</span>
              <button type="button" class="btn btn-ghost btn-sm" onclick={addManualParam}>
                <Plus size={12} />
                Add param
              </button>
            </div>

            {#each formParams as param, idx (idx)}
              <div class="flex flex-col gap-2 rounded-md border border-border bg-panel p-2.5">
                <div class="flex items-center gap-1.5">
                  <input
                    type="text"
                    class="input input-mono h-7 flex-1"
                    placeholder="param_name"
                    aria-label="Parameter {idx + 1} name"
                    bind:value={param.name}
                  />
                  <button
                    type="button"
                    class="btn-icon btn-icon-sm btn-icon-danger"
                    aria-label="Remove parameter {param.name || idx + 1}"
                    onclick={() => removeFormParam(idx)}
                  >
                    <Trash2 size={12} />
                  </button>
                </div>
                <div class="grid grid-cols-2 gap-1.5">
                  <input
                    type="text"
                    class="input input-mono h-7"
                    placeholder="Default value"
                    aria-label="Parameter {param.name || idx + 1} default"
                    bind:value={param.default}
                  />
                  <input
                    type="text"
                    class="input input-mono h-7"
                    placeholder="Choices (a, b)"
                    aria-label="Parameter {param.name || idx + 1} choices"
                    bind:value={param.choicesText}
                  />
                </div>
                <div class="flex flex-wrap items-center gap-3 text-xs text-secondary">
                  <label class="flex cursor-pointer items-center gap-1.5">
                    <input type="checkbox" class="checkbox" bind:checked={param.required} />
                    Required
                  </label>
                  <label
                    class="flex cursor-pointer items-center gap-1.5"
                    title="Opt out of POSIX single-quoting (shows warning before running)"
                  >
                    <input type="checkbox" class="checkbox" bind:checked={param.raw} />
                    <span class={param.raw ? "text-warning" : ""}>Raw (unquoted)</span>
                  </label>
                </div>
              </div>
            {:else}
              <p class="m-0 text-xs text-muted">
                No parameter definitions yet. Click "Detect {"{{params}}"}" after typing placeholders.
              </p>
            {/each}
          </div>
        </div>

        <footer class="flex shrink-0 items-center justify-end gap-2 border-t border-border p-3">
          <button type="button" class="btn btn-secondary btn-sm" onclick={cancelForm}>
            Cancel
          </button>
          <button type="submit" class="btn btn-primary btn-sm" disabled={saving}>
            {saving ? "Saving…" : editingMode === "edit" ? "Save changes" : "Save snippet"}
          </button>
        </footer>
      </form>
    {:else}
      <div class="flex shrink-0 flex-col gap-2 border-b border-border p-3">
        <label class="search-box">
          <Search size={14} class="shrink-0" />
          <input
            type="text"
            placeholder="Search snippets, tags, commands"
            aria-label="Search snippets"
            bind:value={searchQuery}
          />
          {#if searchQuery}
            <button
              type="button"
              class="btn-icon btn-icon-sm"
              aria-label="Clear snippet search"
              onclick={() => (searchQuery = "")}
            >
              <X size={12} />
            </button>
          {/if}
        </label>

        <div class="flex flex-wrap items-center gap-1" role="group" aria-label="Filter by risk">
          {#each [["all", "All"], ["readonly", "Read-only"], ["mutating", "Mutating"], ["destructive", "Destructive"]] as [value, label] (value)}
            <button
              type="button"
              class="chip h-6 px-2 {riskFilter === value ? 'chip-active' : ''}"
              aria-pressed={riskFilter === value}
              onclick={() => (riskFilter = value as typeof riskFilter)}
            >
              {label}
            </button>
          {/each}
        </div>

        <label class="flex cursor-pointer items-center gap-2 text-xs text-muted">
          <input type="checkbox" class="checkbox" bind:checked={sendReadonlyNewline} />
          Execute read-only snippets on terminal insert
        </label>
      </div>

      <div class="min-h-0 flex-1 overflow-y-auto p-3">
        {#if snippetsState.loading && snippetsState.items.length === 0}
          <div class="empty-state py-10">
            <span class="spinner mb-2 size-4 text-accent"></span>
            <div class="empty-state-desc">Loading snippets…</div>
          </div>
        {:else if rankedSnippets.length === 0}
          <div class="empty-state py-10">
            <div class="empty-state-title">
              {snippetsState.items.length === 0 ? "No snippets yet" : "No matching snippets"}
            </div>
            <div class="empty-state-desc">
              {snippetsState.items.length === 0
                ? "Save reusable commands and runbooks with safe POSIX parameter quoting."
                : "Try a different search query or risk filter."}
            </div>
            {#if snippetsState.items.length === 0}
              <button type="button" class="btn btn-primary btn-sm mt-3" onclick={openCreateForm}>
                <Plus size={13} />
                Create snippet
              </button>
            {/if}
          </div>
        {:else}
          <div class="flex flex-col gap-2.5">
            {#each rankedSnippets as snippet (snippet.id)}
              {@const meta = snippetRiskMeta(snippet.risk)}
              <article
                class="flex flex-col gap-2 rounded-lg border border-border bg-panel p-3 transition-colors duration-fast hover:border-border-hover"
                data-snippet-id={snippet.id}
              >
                <div class="flex items-start justify-between gap-2">
                  <div class="min-w-0 flex-1">
                    <div class="flex flex-wrap items-center gap-1.5">
                      <span class="truncate text-sm font-medium text-primary">{snippet.name}</span>
                      <span class="badge badge-mono {meta.badgeClass}">{meta.label}</span>
                    </div>
                    {#if snippet.description}
                      <p class="m-0 mt-0.5 line-clamp-2 text-xs text-muted">{snippet.description}</p>
                    {/if}
                  </div>
                  <div class="flex shrink-0 items-center gap-0.5">
                    <button
                      type="button"
                      class="btn-icon btn-icon-sm"
                      aria-label="Edit snippet {snippet.name}"
                      title="Edit snippet"
                      onclick={() => openEditForm(snippet)}
                    >
                      <Pencil size={13} />
                    </button>
                    <button
                      type="button"
                      class="btn-icon btn-icon-sm btn-icon-danger"
                      aria-label="Delete snippet {snippet.name}"
                      title="Delete snippet"
                      onclick={() => (deleteTarget = snippet)}
                    >
                      <Trash2 size={13} />
                    </button>
                  </div>
                </div>

                <pre
                  class="m-0 max-h-20 overflow-hidden whitespace-pre-wrap break-words rounded border border-border-subtle bg-surface-input px-2 py-1.5 font-mono text-2xs text-secondary"
                >{snippet.body}</pre>

                {#if snippet.tags.length > 0 || snippet.usage_count > 0 || snippet.params.some((p) => p.raw)}
                  <div class="flex flex-wrap items-center gap-1">
                    {#each snippet.tags as tag (tag)}
                      <span class="tag">{tag}</span>
                    {/each}
                    {#if snippet.params.some((p) => p.raw)}
                      <span class="badge badge-warning badge-mono">raw</span>
                    {/if}
                    {#if snippet.usage_count > 0}
                      <span class="ml-auto text-2xs tabular-nums text-muted">
                        Used {snippet.usage_count}×
                      </span>
                    {/if}
                  </div>
                {/if}

                <div class="flex items-center gap-1.5 pt-0.5">
                  <button
                    type="button"
                    class="btn btn-secondary btn-sm flex-1"
                    disabled={!hasActiveTerminal}
                    title={hasActiveTerminal
                      ? snippet.risk === "readonly"
                        ? "Insert command into the active terminal"
                        : "Insert command into the active terminal without trailing newline"
                      : "Open a terminal session first"}
                    onclick={() => void handleInsertAction(snippet)}
                  >
                    <Terminal size={13} />
                    Insert into terminal
                  </button>
                  <button
                    type="button"
                    class="btn btn-ghost btn-sm"
                    disabled={fleetHostCount === 0}
                    title="Preview and launch across fleet in Batch Exec"
                    onclick={() => onRunSnippet(snippet, "fleet")}
                  >
                    <Play size={13} />
                    Run on fleet
                  </button>
                </div>
              </article>
            {/each}
          </div>
        {/if}
      </div>
    {/if}
  </aside>
{/if}

{#if deleteTarget}
  <ModalShell
    open={true}
    role="alertdialog"
    width="sm"
    title={`Delete snippet ${deleteTarget.name}`}
    onClose={() => (deleteTarget = null)}
  >
    <header class="modal-header">
      <h2 class="modal-title">Delete snippet?</h2>
      <button
        type="button"
        class="modal-close"
        aria-label="Cancel delete"
        onclick={() => (deleteTarget = null)}
      >
        <X size={16} />
      </button>
    </header>
    <div class="modal-body">
      <p class="m-0 text-sm text-secondary">
        Remove <strong class="text-primary">{deleteTarget.name}</strong> from your saved snippets? This cannot be undone.
      </p>
    </div>
    <footer class="modal-footer">
      <button type="button" class="btn btn-secondary" onclick={() => (deleteTarget = null)}>
        Cancel
      </button>
      <button type="button" class="btn btn-danger" data-autofocus onclick={() => void confirmDeleteSnippet()}>
        Delete snippet
      </button>
    </footer>
  </ModalShell>
{/if}
