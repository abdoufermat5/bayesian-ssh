<script lang="ts">
  import { Play, ShieldAlert, Terminal, TriangleAlert, X } from "lucide-svelte";
  import ModalShell from "$lib/components/ui/ModalShell.svelte";
  import {
    effectiveSnippetParams,
    recordSnippetUse,
    renderSnippetPreview,
    snippetRiskMeta,
  } from "$lib/stores/snippets.svelte";
  import type { SnippetItem, SnippetPreview } from "$lib/types";

  export type SnippetRunMode = "terminal" | "fleet" | "batch";

  export interface SnippetRunResult {
    rendered: string;
    sendNewline: boolean;
    preview: SnippetPreview;
  }

  interface Props {
    open: boolean;
    snippet: SnippetItem | null;
    mode: SnippetRunMode;
    targetCount?: number;
    activeTerminalName?: string | null;
    onClose: () => void;
    onConfirm: (result: SnippetRunResult) => void | Promise<void>;
  }

  let {
    open,
    snippet,
    mode,
    targetCount = 1,
    activeTerminalName = null,
    onClose,
    onConfirm,
  }: Props = $props();

  let paramValues = $state<Record<string, string>>({});
  let sendReadonlyNewline = $state(false);
  let preview = $state.raw<SnippetPreview | null>(null);
  let previewError = $state<string | null>(null);
  let loadingPreview = $state(false);
  let showConfirmDialog = $state(false);
  let submitting = $state(false);

  const effectiveTargetCount = $derived(mode === "terminal" ? 1 : Math.max(1, targetCount));
  const effectiveParams = $derived(snippet ? effectiveSnippetParams(snippet) : []);
  const riskMeta = $derived(snippet ? snippetRiskMeta(snippet.risk) : null);
  const canSendNewline = $derived(mode === "terminal" && snippet?.risk === "readonly");

  // Reset form values whenever a different snippet opens.
  $effect(() => {
    if (!open || !snippet) {
      showConfirmDialog = false;
      preview = null;
      previewError = null;
      return;
    }
    const initial: Record<string, string> = {};
    for (const param of effectiveSnippetParams(snippet)) {
      initial[param.name] = param.default ?? (param.choices.length > 0 ? param.choices[0] : "");
    }
    paramValues = initial;
    sendReadonlyNewline = false;
    showConfirmDialog = false;
  });

  // Live rendered preview via backend POSIX shell-quoting helper.
  let previewSeq = 0;
  $effect(() => {
    if (!open || !snippet) return;
    const id = snippet.id;
    const count = effectiveTargetCount;
    const snapshot: Record<string, string> = { ...paramValues };
    const seq = ++previewSeq;
    loadingPreview = true;

    void renderSnippetPreview(id, snapshot, count)
      .then((res) => {
        if (seq !== previewSeq) return;
        preview = res;
        previewError = null;
      })
      .catch((err) => {
        if (seq !== previewSeq) return;
        preview = null;
        previewError = String(err);
      })
      .finally(() => {
        if (seq === previewSeq) loadingPreview = false;
      });
  });

  const actionLabel = $derived.by(() => {
    if (mode === "terminal") {
      return canSendNewline && sendReadonlyNewline ? "Insert and run" : "Insert into terminal";
    }
    if (mode === "batch") {
      return "Use in batch run";
    }
    return `Open in batch run (${effectiveTargetCount} ${effectiveTargetCount === 1 ? "host" : "hosts"})`;
  });

  function handlePrimarySubmit(e: SubmitEvent) {
    e.preventDefault();
    if (!preview || previewError || submitting) return;
    if (preview.requires_confirmation) {
      showConfirmDialog = true;
      return;
    }
    void finalizeExecution(preview);
  }

  async function finalizeExecution(resolvedPreview: SnippetPreview) {
    if (!snippet || submitting) return;
    submitting = true;
    try {
      const sendNewline = canSendNewline ? sendReadonlyNewline : false;
      const rendered = sendNewline
        ? resolvedPreview.rendered
        : resolvedPreview.rendered.replace(/[\r\n]+$/, "");
      await recordSnippetUse(snippet.id).catch(() => {});
      await onConfirm({
        rendered,
        sendNewline,
        preview: resolvedPreview,
      });
      showConfirmDialog = false;
      onClose();
    } finally {
      submitting = false;
    }
  }
</script>

{#if open && snippet}
  <ModalShell
    {open}
    title={`Run snippet: ${snippet.name}`}
    {onClose}
    width="form"
  >
    <header class="modal-header">
      <div class="min-w-0">
        <div class="flex flex-wrap items-center gap-2">
          <h2 class="modal-title truncate">{snippet.name}</h2>
          {#if riskMeta}
            <span class="badge badge-mono {riskMeta.badgeClass}">{riskMeta.label}</span>
          {/if}
        </div>
        {#if snippet.description}
          <p class="modal-subtitle">{snippet.description}</p>
        {:else if mode === "terminal" && activeTerminalName}
          <p class="modal-subtitle">Target terminal: {activeTerminalName}</p>
        {:else}
          <p class="modal-subtitle">
            Target: {effectiveTargetCount} {effectiveTargetCount === 1 ? "host" : "hosts"}
          </p>
        {/if}
      </div>
      <button type="button" class="modal-close" aria-label="Close" onclick={onClose}>
        <X size={16} />
      </button>
    </header>

    <form class="flex min-h-0 flex-1 flex-col overflow-hidden" onsubmit={handlePrimarySubmit}>
      <div class="modal-body flex flex-col gap-4 overflow-y-auto">
        {#if effectiveParams.length > 0}
          <div class="flex flex-col gap-3">
            <span class="section-label">Parameters</span>
            {#each effectiveParams as param, idx (param.name)}
              {@const inputId = `snippet-param-${param.name}`}
              <div class="field">
                <div class="flex flex-wrap items-center gap-1.5">
                  <label class="field-label font-mono" for={inputId}>{param.name}</label>
                  {#if param.required}
                    <span class="text-2xs text-error">required</span>
                  {:else}
                    <span class="text-2xs text-muted">optional</span>
                  {/if}
                  {#if param.raw}
                    <span
                      class="badge badge-warning badge-mono"
                      title="Raw interpolation bypasses POSIX single-quoting"
                    >
                      raw: true
                    </span>
                  {/if}
                </div>

                {#if param.choices.length > 0}
                  <select
                    id={inputId}
                    class="input input-mono"
                    value={paramValues[param.name] ?? ""}
                    data-autofocus={idx === 0 ? true : undefined}
                    onchange={(e) => {
                      paramValues = {
                        ...paramValues,
                        [param.name]: (e.currentTarget as HTMLSelectElement).value,
                      };
                    }}
                  >
                    {#if !param.required}
                      <option value="">(empty)</option>
                    {/if}
                    {#each param.choices as choice (choice)}
                      <option value={choice}>{choice}</option>
                    {/each}
                  </select>
                {:else}
                  <input
                    id={inputId}
                    type="text"
                    class="input input-mono"
                    spellcheck="false"
                    autocomplete="off"
                    placeholder={param.default ? `Default: ${param.default}` : `Enter ${param.name}`}
                    value={paramValues[param.name] ?? ""}
                    data-autofocus={idx === 0 ? true : undefined}
                    oninput={(e) => {
                      paramValues = {
                        ...paramValues,
                        [param.name]: (e.currentTarget as HTMLInputElement).value,
                      };
                    }}
                  />
                {/if}

                {#if param.description}
                  <span class="field-hint">{param.description}</span>
                {/if}
              </div>
            {/each}
          </div>
        {/if}

        <div class="flex flex-col gap-2">
          <div class="flex items-center justify-between gap-2">
            <span class="section-label">Rendered command preview</span>
            <span class="text-xs tabular-nums text-muted">
              {mode === "terminal"
                ? activeTerminalName
                  ? `Terminal: ${activeTerminalName}`
                  : "Active terminal"
                : `${effectiveTargetCount} ${effectiveTargetCount === 1 ? "host" : "hosts"}`}
            </span>
          </div>

          {#if preview?.raw_params_used && preview.raw_params_used.length > 0}
            <div class="alert alert-warning" role="status">
              <TriangleAlert size={14} class="mt-0.5 shrink-0" />
              <span>
                <span class="alert-title">Raw unquoted parameters:</span>
                <code class="font-mono">{preview.raw_params_used.join(", ")}</code>
                inserted verbatim without POSIX shell quoting. Inspect carefully before running.
              </span>
            </div>
          {/if}

          {#if previewError}
            <div class="alert alert-error" role="alert">
              <TriangleAlert size={14} class="mt-0.5 shrink-0" />
              <span>{previewError}</span>
            </div>
          {/if}

          <div class="code-block max-h-44 overflow-y-auto" data-testid="snippet-rendered-preview">
            {#if preview}
              <pre class="m-0 whitespace-pre-wrap break-words font-mono text-xs text-primary">{preview.rendered}</pre>
            {:else if loadingPreview}
              <span class="text-xs text-muted">Rendering preview…</span>
            {:else}
              <pre class="m-0 whitespace-pre-wrap break-words font-mono text-xs text-muted">{snippet.body}</pre>
            {/if}
          </div>

          {#if mode === "terminal"}
            {#if canSendNewline}
              <label class="flex cursor-pointer items-center gap-2 text-xs text-secondary">
                <input
                  type="checkbox"
                  class="checkbox"
                  bind:checked={sendReadonlyNewline}
                />
                Send trailing newline immediately (read-only snippet)
              </label>
            {:else}
              <p class="m-0 text-xs text-muted">
                Inserts without a trailing newline so you can inspect the command in the terminal before pressing Enter.
              </p>
            {/if}
          {/if}

          {#if preview?.requires_confirmation}
            <div class="alert alert-warning">
              <ShieldAlert size={14} class="mt-0.5 shrink-0" />
              <span>
                <span class="alert-title">Confirmation required.</span>
                {#if snippet.risk === "destructive"}
                  Destructive snippets always ask for explicit confirmation before running.
                {:else}
                  Mutating snippets targeting more than one host require explicit confirmation.
                {/if}
              </span>
            </div>
          {/if}
        </div>
      </div>

      <footer class="modal-footer">
        <button type="button" class="btn btn-secondary" onclick={onClose}>Cancel</button>
        <button
          type="submit"
          class="btn {snippet.risk === 'destructive' ? 'btn-danger' : 'btn-primary'}"
          disabled={!preview || Boolean(previewError) || submitting}
        >
          {#if mode === "terminal"}
            <Terminal size={14} />
          {:else}
            <Play size={14} />
          {/if}
          {actionLabel}
        </button>
      </footer>
    </form>
  </ModalShell>
{/if}

{#if showConfirmDialog && snippet && preview}
  <ModalShell
    open={true}
    role="alertdialog"
    width="sm"
    title={snippet.risk === "destructive"
      ? `Confirm destructive snippet: ${snippet.name}`
      : `Confirm snippet execution: ${snippet.name}`}
    onClose={() => (showConfirmDialog = false)}
  >
    <header class="modal-header">
      <div class="flex min-w-0 items-center gap-2">
        <ShieldAlert
          size={18}
          class="shrink-0 {snippet.risk === 'destructive' ? 'text-error' : 'text-warning'}"
        />
        <h2 class="modal-title truncate">
          {snippet.risk === "destructive" ? "Confirm destructive snippet" : "Confirm multi-host snippet"}
        </h2>
      </div>
      <button
        type="button"
        class="modal-close"
        aria-label="Cancel confirmation"
        onclick={() => (showConfirmDialog = false)}
      >
        <X size={16} />
      </button>
    </header>

    <div class="modal-body flex flex-col gap-3">
      <p class="m-0 text-sm text-secondary">
        {#if snippet.risk === "destructive"}
          <strong class="text-primary">{snippet.name}</strong> is marked
          <span class="badge badge-error badge-mono">destructive</span>.
          Verify the rendered command before {mode === "terminal" ? "inserting it into the terminal" : `sending it to ${effectiveTargetCount} ${effectiveTargetCount === 1 ? "host" : "hosts"}`}.
        {:else}
          <strong class="text-primary">{snippet.name}</strong> is marked
          <span class="badge badge-warning badge-mono">mutating</span>
          and targets <strong class="text-primary">{effectiveTargetCount} hosts</strong>.
        {/if}
      </p>

      {#if preview.raw_params_used.length > 0}
        <div class="alert alert-warning">
          <TriangleAlert size={14} class="mt-0.5 shrink-0" />
          <span>
            Unquoted raw parameters used:
            <code class="font-mono">{preview.raw_params_used.join(", ")}</code>
          </span>
        </div>
      {/if}

      <div class="code-block max-h-36 overflow-y-auto">
        <pre class="m-0 whitespace-pre-wrap break-words font-mono text-xs text-primary">{preview.rendered}</pre>
      </div>
    </div>

    <footer class="modal-footer">
      <button
        type="button"
        class="btn btn-secondary"
        onclick={() => (showConfirmDialog = false)}
      >
        Cancel
      </button>
      <button
        type="button"
        class="btn {snippet.risk === 'destructive' ? 'btn-danger' : 'btn-primary'}"
        data-autofocus
        disabled={submitting}
        onclick={() => void finalizeExecution(preview!)}
      >
        {mode === "terminal" ? "Confirm insert" : "Confirm and continue"}
      </button>
    </footer>
  </ModalShell>
{/if}
