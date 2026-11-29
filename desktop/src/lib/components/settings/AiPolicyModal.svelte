<script lang="ts">
  import { untrack } from "svelte";
  import { AlertTriangle, X } from "lucide-svelte";
  import ModalShell from "$lib/components/ui/ModalShell.svelte";
  import { appState } from "$lib/stores/appState.svelte";
  import type { AiPolicy } from "$lib/types";
  import PolicyGeneralTab from "./ai-policy/PolicyGeneralTab.svelte";
  import PolicyApprovalsTab from "./ai-policy/PolicyApprovalsTab.svelte";
  import PolicyGuardrailsTab from "./ai-policy/PolicyGuardrailsTab.svelte";
  import PolicyBudgetsTab from "./ai-policy/PolicyBudgetsTab.svelte";
  import {
    addItem,
    clonePolicy,
    parseDurationValid,
    type DraftPolicy,
    type TabId,
  } from "./ai-policy/policyHelpers";

  interface Props {
    /** Existing policy name when editing, or null when creating a new policy. */
    originalName: string | null;
    initialName: string;
    initialPolicy: AiPolicy;
    /** Built-in profile defaults returned by `ai_settings()` (for presets and built-in guardrail previews). */
    profileDefaults: Record<string, AiPolicy>;
    existingNames: string[];
    saving: boolean;
    error: string | null;
    onClose: () => void;
    onSave: (name: string, originalName: string | null, policy: AiPolicy) => void | Promise<void>;
  }

  let {
    originalName,
    initialName,
    initialPolicy,
    profileDefaults,
    existingNames,
    saving,
    error,
    onClose,
    onSave,
  }: Props = $props();

  let activeTab = $state<TabId>("general");
  let name = $state(untrack(() => initialName));
  let draft = $state<DraftPolicy>(untrack(() => clonePolicy(initialPolicy)));
  let allHosts = $state(untrack(() => initialPolicy.scope.tags.includes("*")));
  let attempted = $state(false);
  let showBuiltins = $state(false);

  // Chip inputs
  let tagInput = $state("");
  let hostInput = $state("");
  let inClientInput = $state("");
  let twoPersonInput = $state("");
  let twoPersonHostInput = $state("");
  let readPathInput = $state("");
  let writePathInput = $state("");
  let denyPathInput = $state("");
  let denyCmdInput = $state("");

  const isEditing = $derived(originalName !== null);
  const title = $derived(isEditing ? `Edit policy: ${originalName}` : "New AI policy");

  const builtInForProfile = $derived(profileDefaults[draft.profile] ?? null);
  const builtInDenyPaths = $derived(builtInForProfile?.deny_paths ?? []);
  const builtInDenyCmds = $derived(builtInForProfile?.deny ?? []);
  const builtInReadPaths = $derived(builtInForProfile?.read_paths ?? []);

  // Exclude built-in deny entries when displaying user-added extras if desired,
  // while preserving whatever the user actually stored in config.json.
  const scopeTags = $derived(draft.scope.tags.filter((t) => t !== "*"));

  const suggestedTags = $derived(
    appState.allTags.filter((t) => !scopeTags.includes(t)).slice(0, 8),
  );
  const suggestedHosts = $derived(
    appState.allConnections
      .map((c) => c.name)
      .filter((h) => !draft.scope.hosts.includes(h))
      .slice(0, 6),
  );

  const trimmedName = $derived(name.trim());
  const nameError = $derived.by(() => {
    if (!attempted && !trimmedName) return null;
    if (!trimmedName) return "Give the policy a name (for example, default).";
    if (trimmedName.length > 64) return "Policy name must be 64 characters or fewer.";
    if (!/^[A-Za-z0-9._-]+$/.test(trimmedName)) {
      return "Use only letters, digits, '-', '_', and '.'.";
    }
    if (trimmedName !== originalName && existingNames.includes(trimmedName)) {
      return `A policy named "${trimmedName}" already exists.`;
    }
    return null;
  });

  const scopeEmpty = $derived(!allHosts && scopeTags.length === 0 && draft.scope.hosts.length === 0);
  const scopeError = $derived(
    attempted && scopeEmpty
      ? "Enable All hosts (*) or add at least one tag or host so this policy can match hosts."
      : null,
  );

  const ttlError = $derived(
    (attempted || draft.budgets.run_ttl.trim().length > 0) && !parseDurationValid(draft.budgets.run_ttl)
      ? "Use durations like 30m, 2h, 4h, or 1d."
      : null,
  );

  function selectProfile(profile: AiPolicy["profile"]) {
    draft.profile = profile;
    const preset = profileDefaults[profile];
    if (preset && !isEditing) {
      draft.budgets = { ...preset.budgets };
    }
  }

  function applyProfileDefaults() {
    const preset = profileDefaults[draft.profile];
    if (!preset) return;
    draft.budgets = { ...preset.budgets };
    draft.read_paths = [...preset.read_paths];
    draft.approval = { ...draft.approval, default: preset.approval.default };
    draft.redact = { ...preset.redact };
    draft.allow_tunnels = Boolean(preset.allow_tunnels);
  }

  function addScopeTag(val?: string) {
    const text = (val ?? tagInput).trim();
    if (!text) return;
    if (text === "*") {
      allHosts = true;
    } else {
      draft.scope.tags = addItem(scopeTags, text);
    }
    if (val === undefined) tagInput = "";
  }

  function addScopeHost(val?: string) {
    const text = (val ?? hostInput).trim();
    if (!text) return;
    draft.scope.hosts = addItem(draft.scope.hosts, text);
    if (val === undefined) hostInput = "";
  }

  function handleSubmit(e: SubmitEvent) {
    e.preventDefault();
    attempted = true;

    // Flush any pending text sitting in chip inputs before validating.
    if (tagInput.trim()) addScopeTag();
    if (hostInput.trim()) addScopeHost();
    if (inClientInput.trim()) {
      draft.approval.in_client = addItem(draft.approval.in_client, inClientInput);
      inClientInput = "";
    }
    if (twoPersonInput.trim()) {
      draft.approval.two_person = addItem(draft.approval.two_person, twoPersonInput);
      twoPersonInput = "";
    }
    if (twoPersonHostInput.trim()) {
      draft.approval.two_person_hosts = addItem(draft.approval.two_person_hosts, twoPersonHostInput);
      twoPersonHostInput = "";
    }
    if (readPathInput.trim()) {
      draft.read_paths = addItem(draft.read_paths, readPathInput);
      readPathInput = "";
    }
    if (writePathInput.trim()) {
      draft.write_paths = addItem(draft.write_paths, writePathInput);
      writePathInput = "";
    }
    if (denyPathInput.trim()) {
      draft.deny_paths = addItem(draft.deny_paths, denyPathInput);
      denyPathInput = "";
    }
    if (denyCmdInput.trim()) {
      draft.deny = addItem(draft.deny, denyCmdInput);
      denyCmdInput = "";
    }

    if (nameError || scopeEmpty) {
      activeTab = "general";
      return;
    }
    if (!parseDurationValid(draft.budgets.run_ttl)) {
      activeTab = "budgets";
      return;
    }

    const payload: AiPolicy = {
      ...clonePolicy(draft),
      scope: {
        tags: allHosts ? ["*"] : scopeTags,
        hosts: allHosts ? [] : [...draft.scope.hosts],
      },
      budgets: {
        calls_per_min: Math.max(0, Math.floor(Number(draft.budgets.calls_per_min) || 0)),
        changes_per_run: Math.max(0, Math.floor(Number(draft.budgets.changes_per_run) || 0)),
        run_ttl: draft.budgets.run_ttl.trim(),
        max_denials_per_min: Math.max(0, Math.floor(Number(draft.budgets.max_denials_per_min) || 0)),
      },
    };
    void onSave(trimmedName, originalName, payload);
  }
</script>

<ModalShell open={true} {title} {onClose} width="lg" closeOnEscape={!saving} closeOnBackdrop={!saving}>
  <form class="flex min-h-0 flex-1 flex-col" novalidate onsubmit={handleSubmit}>
    <div class="modal-header">
      <div class="min-w-0">
        <h2 class="modal-title">{title}</h2>
        <p class="modal-subtitle">
          Saved to your environment's <code class="mono">config.json</code>. Restart running AI agents to apply changes.
        </p>
      </div>
      <button type="button" class="modal-close" onclick={onClose} disabled={saving} aria-label="Close">
        <X size={16} />
      </button>
    </div>

    <div
      class="tabs shrink-0 px-5"
      role="tablist"
      tabindex="-1"
      aria-label="Policy sections"
      onkeydown={(e) => {
        const tabs: Array<TabId> = ["general", "approvals", "guardrails", "budgets"];
        const idx = tabs.indexOf(activeTab);
        let next = -1;
        if (e.key === "ArrowRight") next = (idx + 1) % tabs.length;
        else if (e.key === "ArrowLeft") next = (idx - 1 + tabs.length) % tabs.length;
        else if (e.key === "Home") next = 0;
        else if (e.key === "End") next = tabs.length - 1;
        if (next === -1) return;
        e.preventDefault();
        activeTab = tabs[next];
        const buttons = (e.currentTarget as HTMLElement).querySelectorAll<HTMLButtonElement>('[role="tab"]');
        buttons[next]?.focus();
      }}
    >
      <button
        type="button"
        role="tab"
        aria-selected={activeTab === "general"}
        tabindex={activeTab === "general" ? 0 : -1}
        class="tab {activeTab === 'general' ? 'tab-active' : ''}"
        onclick={() => (activeTab = "general")}
      >
        General &amp; scope
        {#if attempted && (nameError || scopeEmpty)}
          <span class="status-dot status-dot-sm status-dot-error" aria-hidden="true"></span>
          <span class="sr-only"> (has errors)</span>
        {/if}
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={activeTab === "approvals"}
        tabindex={activeTab === "approvals" ? 0 : -1}
        class="tab {activeTab === 'approvals' ? 'tab-active' : ''}"
        onclick={() => (activeTab = "approvals")}
      >
        Approvals
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={activeTab === "guardrails"}
        tabindex={activeTab === "guardrails" ? 0 : -1}
        class="tab {activeTab === 'guardrails' ? 'tab-active' : ''}"
        onclick={() => (activeTab = "guardrails")}
      >
        Paths &amp; commands
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={activeTab === "budgets"}
        tabindex={activeTab === "budgets" ? 0 : -1}
        class="tab {activeTab === 'budgets' ? 'tab-active' : ''}"
        onclick={() => (activeTab = "budgets")}
      >
        Budgets &amp; safety
        {#if ttlError}
          <span class="status-dot status-dot-sm status-dot-error" aria-hidden="true"></span>
          <span class="sr-only"> (has errors)</span>
        {/if}
      </button>
    </div>

    <div class="modal-body flex flex-col gap-5 pt-4">
      {#if error}
        <div class="alert alert-error" role="alert">
          <AlertTriangle size={15} class="mt-0.5 shrink-0" />
          <div class="alert-body">{error}</div>
        </div>
      {/if}

      {#if activeTab === "general"}
        <PolicyGeneralTab
          bind:name
          {nameError}
          {saving}
          bind:draft
          hasBuiltInForProfile={Boolean(builtInForProfile)}
          bind:allHosts
          {scopeTags}
          {suggestedTags}
          {suggestedHosts}
          bind:tagInput
          bind:hostInput
          {scopeError}
          onSelectProfile={selectProfile}
          onApplyProfileDefaults={applyProfileDefaults}
          onAddScopeTag={addScopeTag}
          onAddScopeHost={addScopeHost}
        />
      {:else if activeTab === "approvals"}
        <PolicyApprovalsTab
          bind:draft
          bind:inClientInput
          bind:twoPersonInput
          bind:twoPersonHostInput
        />
      {:else if activeTab === "guardrails"}
        <PolicyGuardrailsTab
          bind:draft
          bind:readPathInput
          bind:writePathInput
          bind:denyPathInput
          bind:denyCmdInput
          bind:showBuiltins
          {builtInReadPaths}
          {builtInDenyPaths}
          {builtInDenyCmds}
        />
      {:else if activeTab === "budgets"}
        <PolicyBudgetsTab bind:draft {ttlError} />
      {/if}
    </div>

    <div class="modal-footer">
      <button type="button" class="btn btn-secondary" onclick={onClose} disabled={saving}>Cancel</button>
      <button type="submit" class="btn btn-primary" disabled={saving}>
        {#if saving}<span class="spinner size-3" aria-hidden="true"></span>{/if}
        {isEditing ? "Save policy" : "Create policy"}
      </button>
    </div>
  </form>
</ModalShell>
