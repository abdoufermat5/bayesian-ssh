<script lang="ts">
  import { Check, Plus, RotateCcw, X } from "lucide-svelte";
  import type { AiPolicy } from "$lib/types";
  import { PROFILES, removeItem, type DraftPolicy } from "./policyHelpers";

  interface Props {
    name: string;
    nameError: string | null;
    saving: boolean;
    draft: DraftPolicy;
    hasBuiltInForProfile: boolean;
    allHosts: boolean;
    scopeTags: string[];
    suggestedTags: string[];
    suggestedHosts: string[];
    tagInput: string;
    hostInput: string;
    scopeError: string | null;
    onSelectProfile: (profile: AiPolicy["profile"]) => void;
    onApplyProfileDefaults: () => void;
    onAddScopeTag: (val?: string) => void;
    onAddScopeHost: (val?: string) => void;
  }

  let {
    name = $bindable(),
    nameError,
    saving,
    draft = $bindable(),
    hasBuiltInForProfile,
    allHosts = $bindable(),
    scopeTags,
    suggestedTags,
    suggestedHosts,
    tagInput = $bindable(),
    hostInput = $bindable(),
    scopeError,
    onSelectProfile,
    onApplyProfileDefaults,
    onAddScopeTag,
    onAddScopeHost,
  }: Props = $props();
</script>

<div class="field">
  <label for="ai-policy-name" class="field-label">Policy name</label>
  <input
    id="ai-policy-name"
    type="text"
    class="input input-mono max-w-xs"
    class:input-invalid={Boolean(nameError)}
    aria-invalid={Boolean(nameError) || undefined}
    aria-describedby={nameError ? "ai-policy-name-error" : "ai-policy-name-hint"}
    placeholder="default"
    autocomplete="off"
    spellcheck="false"
    bind:value={name}
    disabled={saving}
    data-autofocus
  />
  {#if nameError}
    <span id="ai-policy-name-error" class="field-error" role="alert">{nameError}</span>
  {:else}
    <span id="ai-policy-name-hint" class="field-hint">
      Named <code class="mono">default</code> applies automatically unless an agent passes
      <code class="mono">--policy &lt;name&gt;</code>.
    </span>
  {/if}
</div>

<div class="field">
  <div class="flex items-center justify-between gap-2">
    <span class="field-label">Profile</span>
    {#if hasBuiltInForProfile}
      <button
        type="button"
        class="btn btn-ghost btn-sm"
        onclick={onApplyProfileDefaults}
        title="Reset budgets, read paths, and approval defaults to this profile's baseline"
      >
        <RotateCcw size={12} />
        Apply {draft.profile} defaults
      </button>
    {/if}
  </div>
  <div
    class="grid grid-cols-1 gap-2 sm:grid-cols-3"
    role="radiogroup"
    tabindex="-1"
    aria-label="Policy profile"
    onkeydown={(e) => {
      const idx = PROFILES.findIndex((p) => p.id === draft.profile);
      let next = -1;
      if (e.key === "ArrowRight" || e.key === "ArrowDown") next = (idx + 1) % PROFILES.length;
      else if (e.key === "ArrowLeft" || e.key === "ArrowUp") next = (idx - 1 + PROFILES.length) % PROFILES.length;
      if (next === -1) return;
      e.preventDefault();
      onSelectProfile(PROFILES[next].id);
      const buttons = (e.currentTarget as HTMLElement).querySelectorAll<HTMLButtonElement>('[role="radio"]');
      buttons[next]?.focus();
    }}
  >
    {#each PROFILES as opt (opt.id)}
      {@const selected = draft.profile === opt.id}
      <button
        type="button"
        role="radio"
        aria-checked={selected}
        tabindex={selected ? 0 : -1}
        class="card card-interactive flex flex-col gap-1 p-3 text-left {selected ? 'card-selected' : ''}"
        onclick={() => onSelectProfile(opt.id)}
      >
        <span class="flex items-center justify-between gap-2">
          <span class="text-sm font-medium text-primary">{opt.label}</span>
          {#if selected}
            <Check size={14} class="shrink-0 text-accent" />
          {/if}
        </span>
        <span class="text-xs leading-snug text-muted">{opt.summary}</span>
      </button>
    {/each}
  </div>
</div>

<div class="flex flex-col gap-3 rounded-lg border border-border bg-panel p-4">
  <label for="ai-scope-all" class="flex cursor-pointer items-center justify-between gap-4">
    <span class="flex min-w-0 flex-col gap-0.5">
      <span class="text-sm font-medium text-primary">Allow all hosts (<code class="mono">*</code>)</span>
      <span class="text-xs text-muted">
        Include every host in this profile. Turn off to restrict the agent to specific tags or hosts.
      </span>
    </span>
    <input id="ai-scope-all" type="checkbox" class="switch" bind:checked={allHosts} />
  </label>

  {#if !allHosts}
    <div class="divider"></div>
    <div class="field">
      <label for="ai-scope-tags" class="field-label">Allowed host tags</label>
      <div class="flex gap-2">
        <input
          id="ai-scope-tags"
          type="text"
          class="input input-mono flex-1"
          placeholder="staging, dev"
          autocomplete="off"
          spellcheck="false"
          bind:value={tagInput}
          onkeydown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              onAddScopeTag();
            }
          }}
        />
        <button type="button" class="btn btn-secondary" onclick={() => onAddScopeTag()}>
          <Plus size={14} />
          Add
        </button>
      </div>
      {#if scopeTags.length > 0}
        <div class="flex flex-wrap gap-1.5 pt-0.5">
          {#each scopeTags as tag (tag)}
            <span class="tag gap-1 pr-0.5">
              {tag}
              <button
                type="button"
                class="btn-icon btn-icon-sm text-muted hover:text-error"
                onclick={() => (draft.scope.tags = removeItem(scopeTags, tag))}
                aria-label="Remove tag {tag}"
              >
                <X size={11} />
              </button>
            </span>
          {/each}
        </div>
      {/if}
      {#if suggestedTags.length > 0}
        <div class="flex flex-wrap items-center gap-1 pt-0.5">
          <span class="text-2xs text-muted">Available tags:</span>
          {#each suggestedTags as tag (tag)}
            <button
              type="button"
              class="min-h-6 rounded-sm border border-border bg-surface-subtle px-1.5 py-0.5 font-mono text-2xs text-secondary transition-colors hover:border-border-hover hover:text-primary"
              onclick={() => onAddScopeTag(tag)}
            >
              + {tag}
            </button>
          {/each}
        </div>
      {/if}
    </div>

    <div class="field">
      <label for="ai-scope-hosts" class="field-label">Allowed specific hosts</label>
      <div class="flex gap-2">
        <input
          id="ai-scope-hosts"
          type="text"
          class="input input-mono flex-1"
          placeholder="prod-api-01, bastion"
          autocomplete="off"
          spellcheck="false"
          bind:value={hostInput}
          onkeydown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              onAddScopeHost();
            }
          }}
        />
        <button type="button" class="btn btn-secondary" onclick={() => onAddScopeHost()}>
          <Plus size={14} />
          Add
        </button>
      </div>
      {#if draft.scope.hosts.length > 0}
        <div class="flex flex-wrap gap-1.5 pt-0.5">
          {#each draft.scope.hosts as h (h)}
            <span class="tag gap-1 pr-0.5">
              {h}
              <button
                type="button"
                class="btn-icon btn-icon-sm text-muted hover:text-error"
                onclick={() => (draft.scope.hosts = removeItem(draft.scope.hosts, h))}
                aria-label="Remove host {h}"
              >
                <X size={11} />
              </button>
            </span>
          {/each}
        </div>
      {/if}
      {#if suggestedHosts.length > 0}
        <div class="flex flex-wrap items-center gap-1 pt-0.5">
          <span class="text-2xs text-muted">Saved hosts:</span>
          {#each suggestedHosts as h (h)}
            <button
              type="button"
              class="min-h-6 rounded-sm border border-border bg-surface-subtle px-1.5 py-0.5 font-mono text-2xs text-secondary transition-colors hover:border-border-hover hover:text-primary"
              onclick={() => onAddScopeHost(h)}
            >
              + {h}
            </button>
          {/each}
        </div>
      {/if}
    </div>
  {/if}

  {#if scopeError}
    <span class="field-error" role="alert">{scopeError}</span>
  {/if}
</div>
