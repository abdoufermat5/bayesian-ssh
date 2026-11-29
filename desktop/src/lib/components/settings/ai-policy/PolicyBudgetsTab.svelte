<script lang="ts">
  import CustomSelect from "$lib/components/ui/CustomSelect.svelte";
  import { REDACT_OPTIONS, TTL_PRESETS, type DraftPolicy } from "./policyHelpers";

  interface Props {
    draft: DraftPolicy;
    ttlError: string | null;
  }

  let { draft = $bindable(), ttlError }: Props = $props();
</script>

<div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
  <div class="field">
    <label for="ai-budget-calls" class="field-label">Calls per minute</label>
    <input
      id="ai-budget-calls"
      type="number"
      min="0"
      max="10000"
      class="input input-mono tabular-nums"
      bind:value={draft.budgets.calls_per_min}
    />
    <span class="field-hint">Rate limit across tool calls. 0 disables the limit.</span>
  </div>

  <div class="field">
    <label for="ai-budget-changes" class="field-label">Changes per run</label>
    <input
      id="ai-budget-changes"
      type="number"
      min="0"
      max="1000"
      class="input input-mono tabular-nums"
      bind:value={draft.budgets.changes_per_run}
    />
    <span class="field-hint">Maximum write/edit mutations per session (0 for observe).</span>
  </div>

  <div class="field">
    <label for="ai-budget-ttl" class="field-label">Run time limit</label>
    <input
      id="ai-budget-ttl"
      type="text"
      class="input input-mono"
      class:input-invalid={Boolean(ttlError)}
      aria-invalid={Boolean(ttlError) || undefined}
      aria-describedby={ttlError ? "ai-budget-ttl-error" : undefined}
      placeholder="2h"
      spellcheck="false"
      bind:value={draft.budgets.run_ttl}
    />
    <div class="flex flex-wrap gap-1">
      {#each TTL_PRESETS as preset (preset)}
        <button
          type="button"
          aria-pressed={draft.budgets.run_ttl.trim() === preset}
          class="btn btn-sm {draft.budgets.run_ttl.trim() === preset ? 'btn-secondary' : 'btn-ghost'}"
          onclick={() => (draft.budgets.run_ttl = preset)}
        >
          {preset}
        </button>
      {/each}
    </div>
    {#if ttlError}
      <span id="ai-budget-ttl-error" class="field-error" role="alert">{ttlError}</span>
    {/if}
  </div>

  <div class="field">
    <label for="ai-budget-denials" class="field-label">Pause after denials / min</label>
    <input
      id="ai-budget-denials"
      type="number"
      min="0"
      max="100"
      class="input input-mono tabular-nums"
      bind:value={draft.budgets.max_denials_per_min}
    />
    <span class="field-hint">Circuit breaker threshold within one minute (0 turns it off).</span>
  </div>
</div>

<div class="flex flex-col gap-3 rounded-lg border border-border bg-panel p-4">
  <label for="ai-redact-vault" class="flex cursor-pointer items-center justify-between gap-4">
    <span class="flex min-w-0 flex-col gap-0.5">
      <span class="text-sm font-medium text-primary">Hide vault secrets from the agent</span>
      <span class="text-xs text-muted">
        Replace known secret values before command output is returned to the AI model.
      </span>
    </span>
    <input id="ai-redact-vault" type="checkbox" class="switch" bind:checked={draft.redact.vault_secrets} />
  </label>

  <div class="divider"></div>

  <div class="flex flex-wrap items-center justify-between gap-4">
    <div class="flex min-w-0 flex-col gap-0.5">
      <label for="ai-redact-patterns" class="text-sm font-medium text-primary">Secret pattern redaction</label>
      <span class="text-xs text-muted">Automatically mask AWS keys, private keys, and bearer tokens.</span>
    </div>
    <div class="w-48">
      <CustomSelect
        id="ai-redact-patterns"
        ariaLabel="Secret pattern redaction"
        options={REDACT_OPTIONS}
        bind:value={draft.redact.patterns}
      />
    </div>
  </div>

  <div class="divider"></div>

  <label for="ai-allow-tunnels" class="flex cursor-pointer items-center justify-between gap-4">
    <span class="flex min-w-0 flex-col gap-0.5">
      <span class="text-sm font-medium text-primary">
        Allow loopback-only ephemeral tunnels (<code class="mono">127.0.0.1</code>, max 4/run, auto-closed on stop)
      </span>
      <span class="text-xs text-muted">
        Opt-in permission for agents to open temporary local port forwards bound strictly to loopback. Disabled by default.
      </span>
    </span>
    <input id="ai-allow-tunnels" type="checkbox" class="switch" bind:checked={draft.allow_tunnels} />
  </label>
</div>
