<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { untrack } from "svelte";
  import { SvelteSet } from "svelte/reactivity";
  import { Maximize2, Minimize2, TriangleAlert, X } from "lucide-svelte";
  import type { Connection, SnippetItem } from "$lib/types";
  import { notify } from "$lib/stores/notifications.svelte";
  import { loadSnippets } from "$lib/stores/snippets.svelte";
  import { copyTextWithFallback } from "$lib/utils/clipboard";
  import ModalShell from "$lib/components/ui/ModalShell.svelte";
  import SnippetRunModal from "$lib/components/modals/SnippetRunModal.svelte";
  import BatchHostPicker from "./batch-exec/BatchHostPicker.svelte";
  import BatchCommandEditor from "./batch-exec/BatchCommandEditor.svelte";
  import BatchResultsPanel from "./batch-exec/BatchResultsPanel.svelte";
  import BatchHistoryTab from "./batch-exec/BatchHistoryTab.svelte";
  import BatchTemplatesTab from "./batch-exec/BatchTemplatesTab.svelte";
  import {
    buildExportContent,
    downloadExportFile,
    formatCopyOutput,
    loadStoredTemplates,
    saveStoredTemplates,
    type BatchExecHostResult,
    type BatchRunRecord,
    type BatchTabId,
    type CommandTemplate,
    type EnvStatus,
    type ExportFormat,
    type OutputTab,
  } from "./batch-exec/batchTypes";

  interface Props {
    show: boolean;
    connections: Connection[];
    initialCommand?: string | null;
    onClose: () => void;
  }

  let { show, connections, initialCommand = null, onClose }: Props = $props();

  // ─── Modal state ─────────────────────────────────────────────────────────────
  let activeTab = $state<BatchTabId>("execute");
  let isFullscreen = $state(false);
  let initialized = $state(false);

  // ─── Execution state ─────────────────────────────────────────────────────────
  const MAX_VISIBLE_TAGS = 5;
  const selectedIds = new SvelteSet<string>();
  let hostFilter = $state("");
  let tagFilter = $state<string | null>(null);
  let showAllTags = $state(false);
  let command = $state("uptime");
  let dryRun = $state(true);
  let timeoutSecs = $state(10);
  let running = $state(false);
  let results = $state.raw<BatchExecHostResult[] | null>(null);
  const expandedResults = new SvelteSet<string>();
  let outputTab = $state<OutputTab>("all");
  let copiedId = $state<string | null>(null);
  let exportFormat = $state<ExportFormat>("md");

  // ─── Templates & history ─────────────────────────────────────────────────────
  let history = $state.raw<BatchRunRecord[]>([]);
  let templates = $state.raw<CommandTemplate[]>([]);
  let newTemplateName = $state("");
  let newTemplateCmd = $state("");

  // ─── Environment status ──────────────────────────────────────────────────────
  let envStatus = $state<EnvStatus | null>(null);
  let envWarningDismissed = $state(false);

  // ─── Saved snippets picker ───────────────────────────────────────────────────
  let showSnippetPicker = $state(false);
  let snippetPickerQuery = $state("");
  let snippetRunTarget = $state<SnippetItem | null>(null);

  $effect(() => {
    if (show && !initialized) {
      untrack(() => replaceSelection(connections.map((c) => c.id)));
      if (initialCommand && initialCommand.trim()) {
        command = initialCommand;
      }
      initialized = true;
      invoke<EnvStatus>("get_env_status")
        .then((s) => (envStatus = s))
        .catch(() => {});
      void untrack(() => loadSnippets()).catch(() => {});
      loadHistory();
      templates = loadStoredTemplates();
    } else if (!show) {
      initialized = false;
      results = null;
      envWarningDismissed = false;
      showAllTags = false;
      showSnippetPicker = false;
      snippetPickerQuery = "";
      snippetRunTarget = null;
    }
  });

  const prodIds = $derived(
    new Set(
      connections
        .filter((c) => c.name.toLowerCase().includes("prod") || c.tags.some((t) => t.toLowerCase().includes("prod")))
        .map((c) => c.id),
    ),
  );

  const allTags = $derived.by(() => {
    const set = new Set<string>();
    for (const c of connections) for (const t of c.tags) set.add(t);
    return Array.from(set).sort();
  });

  const visibleTags = $derived.by(() => {
    if (showAllTags || allTags.length <= MAX_VISIBLE_TAGS) return allTags;
    const top = allTags.slice(0, MAX_VISIBLE_TAGS);
    if (tagFilter && !top.includes(tagFilter)) {
      return [...top.slice(0, MAX_VISIBLE_TAGS - 1), tagFilter];
    }
    return top;
  });
  const hiddenTagCount = $derived(Math.max(0, allTags.length - visibleTags.length));

  const filteredConnections = $derived.by(() => {
    const q = hostFilter.trim().toLowerCase();
    if (!q && !tagFilter) return connections;
    return connections.filter(
      (c) =>
        (!tagFilter || c.tags.includes(tagFilter)) &&
        (!q ||
          c.name.toLowerCase().includes(q) ||
          c.host.toLowerCase().includes(q) ||
          c.user.toLowerCase().includes(q) ||
          c.tags.some((t) => t.toLowerCase().includes(q))),
    );
  });

  const targetedConnections = $derived(connections.filter((c) => selectedIds.has(c.id)));
  const hasProductionTarget = $derived(targetedConnections.some((c) => prodIds.has(c.id)));
  const isFiltered = $derived(hostFilter.trim() !== "" || tagFilter !== null);
  const failedCount = $derived(results ? results.filter((r) => !r.success).length : 0);

  const showEnvWarning = $derived(
    !envWarningDismissed && (envStatus?.warnings?.length ?? 0) > 0,
  );

  function toggleSelect(id: string) {
    if (selectedIds.has(id)) selectedIds.delete(id);
    else selectedIds.add(id);
  }

  function replaceSelection(ids: Iterable<string>) {
    selectedIds.clear();
    for (const id of ids) selectedIds.add(id);
  }

  /** Selects every visible host (all hosts when no filter is active). */
  function selectAll() {
    for (const c of isFiltered ? filteredConnections : connections) selectedIds.add(c.id);
  }

  /** Clears the visible hosts (all hosts when no filter is active). */
  function selectNone() {
    if (!isFiltered) {
      selectedIds.clear();
      return;
    }
    for (const c of filteredConnections) selectedIds.delete(c.id);
  }

  function selectInvert() {
    replaceSelection(connections.filter((c) => !selectedIds.has(c.id)).map((c) => c.id));
  }

  function selectProdOnly() {
    replaceSelection(prodIds);
  }

  function selectNonProd() {
    replaceSelection(connections.filter((c) => !prodIds.has(c.id)).map((c) => c.id));
  }

  // ─── Storage helpers ─────────────────────────────────────────────────────────
  function loadHistory() {
    // Batch command history is kept in-memory for the session only; clear any
    // legacy plaintext history previously stored in localStorage.
    try {
      localStorage.removeItem("bayesian-ssh-batch-history");
    } catch {}
  }

  function clearHistory() {
    history = [];
    try {
      localStorage.removeItem("bayesian-ssh-batch-history");
    } catch {}
    notify("Batch history cleared", "info");
  }

  function addTemplate() {
    if (!newTemplateName.trim() || !newTemplateCmd.trim()) return;
    templates = [
      ...templates,
      { id: `user-${Date.now()}`, name: newTemplateName.trim(), command: newTemplateCmd.trim() },
    ];
    saveStoredTemplates(templates);
    newTemplateName = "";
    newTemplateCmd = "";
    notify("Template added", "success");
  }

  function deleteTemplate(id: string) {
    templates = templates.filter((t) => t.id !== id);
    saveStoredTemplates(templates);
    notify("Template removed", "info");
  }

  function applyTemplate(cmd: string) {
    command = cmd;
    activeTab = "execute";
  }

  function showResults(res: BatchExecHostResult[]) {
    results = res;
    outputTab = "all";
    expandedResults.clear();
    // Few hosts: open everything. Otherwise open only the failures.
    for (const r of res) if (res.length <= 3 || !r.success) expandedResults.add(r.connection_id);
  }

  // ─── Execution ───────────────────────────────────────────────────────────────
  async function executeBatch() {
    if (selectedIds.size === 0) {
      notify("Select at least one host.", "error");
      return;
    }
    if (!command.trim()) {
      notify("Enter a command to run.", "error");
      return;
    }

    const connectionIds = targetedConnections.map((c) => c.id);
    running = true;
    results = null;
    const startedAt = Date.now();
    try {
      const res = await invoke<BatchExecHostResult[]>("run_batch_command", {
        connectionIds,
        command: command.trim(),
        dryRun,
        timeoutSecs: Number(timeoutSecs),
      });
      showResults(res);

      const record: BatchRunRecord = {
        id: crypto.randomUUID(),
        timestamp: startedAt,
        command: command.trim(),
        hostIds: connectionIds,
        targetCount: connectionIds.length,
        dryRun,
        results: res,
        durationMs: Date.now() - startedAt,
      };
      history = [record, ...history].slice(0, 100);

      notify(
        dryRun ? `Dry run previewed on ${res.length} host(s)` : `Command ran on ${res.length} host(s)`,
        "success",
      );
    } catch (err) {
      notify(`Batch execution failed: ${err}`, "error");
    } finally {
      running = false;
    }
  }

  function loadRunToExecute(item: BatchRunRecord) {
    const recordedIds = item.hostIds ?? item.results?.map((r) => r.connection_id) ?? [];
    const existingIds = new Set(connections.map((c) => c.id));
    const restoredIds = recordedIds.filter((id) => existingIds.has(id));
    command = item.command;
    dryRun = item.dryRun;
    results = null;
    replaceSelection(restoredIds);
    activeTab = "execute";
    if (restoredIds.length === 0) {
      notify("None of the hosts from that run exist anymore. Select hosts before running.", "error");
    } else if (restoredIds.length < recordedIds.length) {
      notify(
        `Restored ${restoredIds.length} of ${recordedIds.length} host(s) from that run. Review before running.`,
        "info",
      );
    }
  }

  function exportResults(): void {
    if (!results || results.length === 0) return;
    const content = buildExportContent(exportFormat, command, dryRun, results);
    downloadExportFile(exportFormat, content);
  }

  function copyOutput(r: BatchExecHostResult) {
    copyTextWithFallback(formatCopyOutput(r));
    copiedId = r.connection_id;
    setTimeout(() => (copiedId = null), 2000);
  }

  function toggleExpanded(id: string) {
    if (expandedResults.has(id)) expandedResults.delete(id);
    else expandedResults.add(id);
  }

  function handleModalKeydown(e: KeyboardEvent) {
    const isMod = e.ctrlKey || e.metaKey;
    if (isMod && e.key === "Enter" && !running) {
      e.preventDefault();
      void executeBatch();
      return;
    }
    if (e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement) return;
    if (isMod && e.shiftKey && e.key.toLowerCase() === "d") {
      e.preventDefault();
      dryRun = !dryRun;
    }
  }
</script>

<svelte:window onkeydown={(e) => { if (show && !snippetRunTarget) handleModalKeydown(e); }} />

{#if show}
  <ModalShell
    open={show}
    title="Run command on hosts"
    {onClose}
    width={isFullscreen ? "full" : "lg"}
    panelStyle={isFullscreen ? "" : "max-width: 1120px; height: min(780px, calc(100dvh - 48px));"}
    overlayStyle={isFullscreen ? "padding: 0" : ""}
  >
    <header class="modal-header">
      <div class="min-w-0">
        <h2 class="modal-title">Run command on hosts</h2>
        <p class="modal-subtitle">Run one command on several hosts in parallel. Preview with a dry run first.</p>
      </div>
      <div class="flex shrink-0 items-center gap-0.5">
        <button
          type="button"
          class="btn-icon"
          aria-label={isFullscreen ? "Restore size" : "Maximize"}
          title={isFullscreen ? "Restore size" : "Maximize"}
          onclick={() => (isFullscreen = !isFullscreen)}
        >
          {#if isFullscreen}<Minimize2 size={14} />{:else}<Maximize2 size={14} />{/if}
        </button>
        <button type="button" class="modal-close mr-0 mt-0" aria-label="Close" onclick={onClose}>
          <X size={16} />
        </button>
      </div>
    </header>

    <div
      class="tabs shrink-0 px-5"
      role="tablist"
      tabindex="-1"
      aria-label="Batch sections"
      onkeydown={(e) => {
        const tabs: Array<BatchTabId> = ["execute", "history", "templates"];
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
        aria-selected={activeTab === "execute"}
        tabindex={activeTab === "execute" ? 0 : -1}
        class="tab {activeTab === 'execute' ? 'tab-active' : ''}"
        onclick={() => (activeTab = "execute")}
      >
        Run
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={activeTab === "history"}
        tabindex={activeTab === "history" ? 0 : -1}
        class="tab {activeTab === 'history' ? 'tab-active' : ''}"
        onclick={() => (activeTab = "history")}
      >
        History
        {#if history.length > 0}<span class="count">{history.length}</span>{/if}
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={activeTab === "templates"}
        tabindex={activeTab === "templates" ? 0 : -1}
        class="tab {activeTab === 'templates' ? 'tab-active' : ''}"
        onclick={() => (activeTab = "templates")}
      >
        Templates
      </button>
    </div>

    {#if showEnvWarning}
      <div class="alert alert-warning mx-5 mt-3 shrink-0 items-center">
        <TriangleAlert size={14} class="shrink-0" />
        <span class="min-w-0 flex-1"><span class="alert-title">SSH environment:</span> {envStatus?.warnings[0]}</span>
        <button
          type="button"
          class="btn-icon btn-icon-sm text-warning"
          aria-label="Dismiss warning"
          onclick={() => (envWarningDismissed = true)}
        >
          <X size={14} />
        </button>
      </div>
    {/if}

    {#if activeTab === "execute"}
      <div class="flex min-h-0 flex-1 overflow-hidden">
        <BatchHostPicker
          totalConnections={connections.length}
          selectedCount={selectedIds.size}
          {filteredConnections}
          {selectedIds}
          {prodIds}
          {allTags}
          {visibleTags}
          {hiddenTagCount}
          maxVisibleTags={MAX_VISIBLE_TAGS}
          bind:hostFilter
          bind:tagFilter
          bind:showAllTags
          onToggleSelect={toggleSelect}
          onSelectAll={selectAll}
          onSelectNone={selectNone}
          onSelectInvert={selectInvert}
          onSelectProdOnly={selectProdOnly}
          onSelectNonProd={selectNonProd}
        />

        <!-- Command + results -->
        <section class="flex min-w-0 flex-1 flex-col">
          <BatchCommandEditor
            bind:command
            bind:dryRun
            bind:timeoutSecs
            {running}
            selectedCount={selectedIds.size}
            {hasProductionTarget}
            {templates}
            bind:showSnippetPicker
            bind:snippetPickerQuery
            onSelectSnippet={(snippet) => (snippetRunTarget = snippet)}
            onSaveAsTemplate={() => {
              newTemplateCmd = command.trim();
              newTemplateName = command.trim().split(" ")[0] || "Custom";
              activeTab = "templates";
            }}
            onExecute={executeBatch}
          />

          <BatchResultsPanel
            {running}
            selectedCount={selectedIds.size}
            {timeoutSecs}
            {results}
            {failedCount}
            {expandedResults}
            bind:outputTab
            bind:exportFormat
            {copiedId}
            onToggleExpanded={toggleExpanded}
            onCopyOutput={copyOutput}
            onExportResults={exportResults}
          />
        </section>
      </div>
    {:else if activeTab === "history"}
      <BatchHistoryTab
        {history}
        onClearHistory={clearHistory}
        onInspect={(item) => {
          command = item.command;
          dryRun = item.dryRun;
          showResults(item.results);
          activeTab = "execute";
        }}
        onRunAgain={loadRunToExecute}
      />
    {:else}
      <BatchTemplatesTab
        {templates}
        bind:newTemplateName
        bind:newTemplateCmd
        onAddTemplate={addTemplate}
        onDeleteTemplate={deleteTemplate}
        onApplyTemplate={applyTemplate}
      />
    {/if}
  </ModalShell>

  <SnippetRunModal
    open={Boolean(snippetRunTarget)}
    snippet={snippetRunTarget}
    mode="batch"
    targetCount={Math.max(selectedIds.size, 1)}
    onClose={() => (snippetRunTarget = null)}
    onConfirm={({ rendered }) => {
      command = rendered;
      activeTab = "execute";
      notify("Snippet loaded into batch command", "info");
    }}
  />
{/if}
