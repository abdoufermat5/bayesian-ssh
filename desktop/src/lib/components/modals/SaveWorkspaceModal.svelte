<script lang="ts">
  import { LayoutGrid, X } from "lucide-svelte";
  import ModalShell from "$lib/components/ui/ModalShell.svelte";
  import {
    captureCurrentLayout,
    formatWorkspaceSummary,
    saveCurrentWorkspace,
    summarizeWorkspaceLayout,
  } from "$lib/stores/workspaces.svelte";

  interface Props {
    open: boolean;
    onClose: () => void;
  }

  let { open, onClose }: Props = $props();

  let name = $state("");
  let description = $state("");
  let error = $state<string | null>(null);
  let saving = $state(false);

  const layoutPreview = $derived.by(() => {
    if (!open) return null;
    const layout = captureCurrentLayout();
    return summarizeWorkspaceLayout(JSON.stringify(layout));
  });

  $effect(() => {
    if (open) {
      name = "";
      description = "";
      error = null;
      saving = false;
    }
  });

  async function handleSubmit(e: SubmitEvent) {
    e.preventDefault();
    if (saving) return;
    const trimmed = name.trim();
    if (!trimmed) {
      error = "Workspace name is required.";
      return;
    }
    saving = true;
    error = null;
    try {
      await saveCurrentWorkspace(trimmed, description);
      onClose();
    } catch (err: unknown) {
      error = String(err);
    } finally {
      saving = false;
    }
  }
</script>

<ModalShell {open} title="Save workspace layout" {onClose} width="sm">
  <div class="modal-header">
    <div class="flex items-center gap-2">
      <LayoutGrid size={16} class="text-accent" aria-hidden="true" />
      <h2 class="modal-title">Save current layout</h2>
    </div>
    <button
      type="button"
      class="modal-close"
      aria-label="Close"
      onclick={onClose}
    >
      <X size={16} />
    </button>
  </div>

  <form onsubmit={handleSubmit} class="modal-body flex flex-col gap-3">
    {#if layoutPreview}
      <p class="m-0 rounded-md border border-border bg-surface-subtle px-2.5 py-2 text-xs text-secondary">
        Captures <strong class="text-primary">{formatWorkspaceSummary(layoutPreview)}</strong> using pinned host references.
      </p>
    {/if}

    <div class="flex flex-col gap-1">
      <label for="workspace-name-input" class="text-xs font-medium text-secondary">
        Workspace name
      </label>
      <input
        id="workspace-name-input"
        type="text"
        class="input"
        placeholder="e.g. prod-triage"
        maxlength={128}
        required
        data-autofocus
        bind:value={name}
      />
    </div>

    <div class="flex flex-col gap-1">
      <label for="workspace-desc-input" class="text-xs font-medium text-secondary">
        Description <span class="text-muted">(optional)</span>
      </label>
      <input
        id="workspace-desc-input"
        type="text"
        class="input"
        placeholder="e.g. API + DB panes side by side"
        maxlength={512}
        bind:value={description}
      />
    </div>

    {#if error}
      <p class="m-0 text-xs text-error" role="alert">{error}</p>
    {/if}

    <div class="modal-footer -mx-5 -mb-4 mt-1">
      <button type="button" class="btn btn-ghost" onclick={onClose} disabled={saving}>
        Cancel
      </button>
      <button type="submit" class="btn btn-primary" disabled={saving || !name.trim()}>
        {saving ? "Saving…" : "Save workspace"}
      </button>
    </div>
  </form>
</ModalShell>
