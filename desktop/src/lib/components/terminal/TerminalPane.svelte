<script lang="ts">
  import {
    Bell,
    BookmarkPlus,
    Bot,
    Check,
    ChevronDown,
    ChevronUp,
    Copy,
    CornerDownLeft,
    FileText,
    FolderOpen,
    FolderUp,
    Minimize2,
    RefreshCw,
    Search,
    TriangleAlert,
    X,
  } from "lucide-svelte";
  import type { Connection } from "$lib/types";
  import { appState } from "$lib/stores/appState.svelte";
  import { openFilesAt } from "$lib/stores/filesHost.svelte";
  import { notify } from "$lib/stores/notifications.svelte";
  import { copyTextWithFallback } from "$lib/utils/clipboard";
  import { HOST_SHORTCUTS, TERMINAL_SHORTCUTS } from "$lib/shortcuts";
  import {
    browseFilesForTab,
    cancelConnect,
    closeTerminalSearch,
    copyLastCommand,
    copyLastOutput,
    disconnectTab,
    dismissTabHandoffContext,
    dismissTriggerAlert,
    getTerminalState,
    insertTabCommandWithoutExecute,
    navigateCommandBlock,
    retryConnect,
    sanitizeNonExecutingCommand,
    saveLastCommandAsSnippet,
    unsplitTab,
    type TerminalTab,
  } from "$lib/stores/terminal.svelte";
  import { cssPercent, type Rect } from "$lib/utils/split-layout";
  import { isBastionOrKerberos } from "$lib/utils/terminal-safety";
  import { focusOnMount, hostLine, statusDot } from "$lib/utils/terminal-status";

  interface Props {
    tab: TerminalTab;
    /** Place in the split, when the tab is shown beside others. */
    rect: Rect | undefined;
    active: boolean;
    /** Hosts, to find the one to edit after a failed connect. */
    connections: Connection[];
  }

  let { tab, rect, active, connections }: Props = $props();

  const terminalState = getTerminalState();

  const CANCEL_KEY = TERMINAL_SHORTCUTS.find((s) => s.id === "term-cancel")?.combos[0].join("+") ?? "Esc";
  const CONNECT_CLI = HOST_SHORTCUTS.find((s) => s.id === "host-connect")?.cli ?? "bssh connect <host>";

  let searchQuery = $state("");
  let dragOverFiles = $state(false);
  let droppedFileNames = $state<string[]>([]);
  let dropRemoteDir = $state("~");
  let handoffCommandDraft = $state("");
  let lastHandoffId = $state<string | null>(null);
  let handoffCopied = $state(false);

  $effect(() => {
    const ctx = tab.handoffContext;
    if (!ctx) {
      lastHandoffId = null;
      handoffCommandDraft = "";
      return;
    }
    if (ctx.handoffId !== lastHandoffId) {
      lastHandoffId = ctx.handoffId;
      handoffCommandDraft = ctx.suggestedCommand ? sanitizeNonExecutingCommand(ctx.suggestedCommand) : "";
      handoffCopied = false;
    }
  });

  async function insertHandoffCommand() {
    const clean = sanitizeNonExecutingCommand(handoffCommandDraft);
    if (!clean) return;
    try {
      await insertTabCommandWithoutExecute(tab.id, clean);
      notify("Command inserted into terminal without pressing Enter", "info");
    } catch (e: unknown) {
      notify(`Could not insert command: ${String(e)}`, "error");
    }
  }

  function copyHandoffCommand() {
    const clean = sanitizeNonExecutingCommand(handoffCommandDraft);
    if (!clean) return;
    copyTextWithFallback(clean);
    handoffCopied = true;
    notify("Suggested command copied", "success");
    setTimeout(() => {
      handoffCopied = false;
    }, 1500);
  }

  const isBroadcasting = $derived(
    terminalState.broadcastMode !== "off" && terminalState.broadcastTargetIds.includes(tab.id),
  );
  const usesBastionOrKrb = $derived(isBastionOrKerberos(tab.conn));
  const canBrowseFiles = $derived(Boolean(tab.conn && appState.settings.enable_sftp !== false));
  const hasCommandBlocks = $derived(tab.commandBlockCount > 0);
  const showPaneToolbar = $derived(
    Boolean(rect || canBrowseFiles || tab.lastCwd || hasCommandBlocks || tab.triggerAlert),
  );

  function handleDragOver(e: DragEvent) {
    if (!e.dataTransfer?.types?.includes("Files")) return;
    e.preventDefault();
    dragOverFiles = true;
  }

  function handleDragLeave() {
    dragOverFiles = false;
  }

  function handleDrop(e: DragEvent) {
    if (!e.dataTransfer?.files?.length) return;
    e.preventDefault();
    dragOverFiles = false;
    droppedFileNames = Array.from(e.dataTransfer.files).map((f) => f.name);
    dropRemoteDir = tab.lastCwd ?? "~";
  }

  function openFilesForHost() {
    if (tab.conn) {
      openFilesAt(tab.conn.id, dropRemoteDir || tab.lastCwd);
    }
    droppedFileNames = [];
  }

  function handlePaneKeydown(e: KeyboardEvent) {
    if (e.defaultPrevented) return;
    if (!e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
    if (e.key !== "ArrowUp" && e.key !== "ArrowDown") return;
    const target = e.target as HTMLElement | null;
    if (
      target &&
      !target.classList.contains("xterm-helper-textarea") &&
      (target.tagName === "INPUT" || target.tagName === "TEXTAREA")
    ) {
      return;
    }
    const dir = e.key === "ArrowUp" ? "up" : "down";
    if (navigateCommandBlock(tab.id, dir)) {
      e.preventDefault();
      e.stopPropagation();
    }
  }

  // Ticks once a second while connecting, for the elapsed time.
  let now = $state(Date.now());
  $effect(() => {
    if (tab.status !== "connecting") return;
    now = Date.now();
    const timer = setInterval(() => (now = Date.now()), 1000);
    return () => clearInterval(timer);
  });

  const elapsed = $derived.by(() => {
    const seconds = Math.max(0, Math.floor((now - tab.connectStartedAt) / 1000));
    return seconds < 60 ? `${seconds}s` : `${Math.floor(seconds / 60)}m ${seconds % 60}s`;
  });

  const target = $derived(tab.conn ? hostLine(tab.conn) : tab.name);

  function runSearch(backwards = false) {
    if (!searchQuery) return;
    if (tab.searchAddon) {
      if (backwards) tab.searchAddon.findPrevious(searchQuery);
      else tab.searchAddon.findNext(searchQuery);
      return;
    }
    const q = searchQuery;
    void tab.ensureSearchAddon().then((addon) => {
      if (!addon || searchQuery !== q) return;
      if (backwards) addon.findPrevious(q);
      else addon.findNext(q);
    });
  }

  function closeSearch() {
    tab.searchAddon?.clearDecorations();
    closeTerminalSearch(tab.id);
    tab.term?.focus();
  }

  function editHost() {
    const conn = connections.find((c) => c.name === tab.connectionName) ?? tab.conn;
    if (conn) appState.openEditModal(conn);
  }

  /** Clicking or focusing a split pane makes its tab the active one. */
  function activate() {
    if (rect && !active) terminalState.activeTabId = tab.id;
  }

  function focusOnShow(node: HTMLElement) {
    requestAnimationFrame(() => node.focus());
  }
</script>

<div
  class="absolute box-border overflow-hidden {rect ? 'split-pane p-1' : 'inset-0 p-2'}"
  class:split-pane-focused={!!rect && active}
  class:split-pane-broadcast={isBroadcasting}
  class:hidden={!rect && !active}
  style:left={rect ? cssPercent(rect.x) : undefined}
  style:top={rect ? cssPercent(rect.y) : undefined}
  style:width={rect ? cssPercent(rect.w) : undefined}
  style:height={rect ? cssPercent(rect.h) : undefined}
  role="tabpanel"
  tabindex="-1"
  aria-label={tab.remoteTitle ?? tab.name}
  onfocusin={activate}
  onpointerdowncapture={activate}
  onkeydown={handlePaneKeydown}
  ondragover={handleDragOver}
  ondragleave={handleDragLeave}
  ondrop={handleDrop}
>
  {#if tab.showSearch}
    <div class="popover absolute right-4 top-2 z-10 flex items-center gap-0.5 focus-within:border-border-focus focus-within:ring-2 focus-within:ring-accent/30">
      <Search size={14} class="ml-1.5 shrink-0 text-muted" aria-hidden="true" />
      <input
        type="text"
        placeholder="Find in scrollback"
        aria-label="Find in scrollback"
        class="h-7 w-52 min-w-0 bg-transparent px-1.5 text-sm text-primary outline-none placeholder:text-muted"
        bind:value={searchQuery}
        use:focusOnMount
        oninput={() => runSearch()}
        onkeydown={(e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            runSearch(e.shiftKey);
          } else if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            closeSearch();
          }
        }}
      />
      <button
        type="button"
        class="btn-icon btn-icon-sm"
        aria-label="Previous match"
        title="Previous match (Shift+Enter)"
        onclick={() => runSearch(true)}
      >
        <ChevronUp size={14} />
      </button>
      <button
        type="button"
        class="btn-icon btn-icon-sm"
        aria-label="Next match"
        title="Next match (Enter)"
        onclick={() => runSearch()}
      >
        <ChevronDown size={14} />
      </button>
      <span class="mx-0.5 h-4 w-px bg-border" aria-hidden="true"></span>
      <button type="button" class="btn-icon btn-icon-sm" aria-label="Close search" title="Close (Esc)" onclick={closeSearch}>
        <X size={14} />
      </button>
    </div>
  {/if}

  <div class="flex h-full w-full flex-col">
    {#if showPaneToolbar}
      <div
        class="flex h-6 shrink-0 items-center gap-1.5 px-1 text-xs {active ? 'text-primary' : 'text-muted'}"
        role="toolbar"
        aria-label="Pane actions"
      >
        {#if rect}
          <span class="status-dot status-dot-sm {statusDot(tab.status)}" aria-hidden="true"></span>
          <span class="sr-only">{tab.status}</span>
          <span class="min-w-0 flex-1 truncate font-medium">{tab.remoteTitle?.trim() || tab.name}</span>
        {/if}
        {#if tab.lastCwd}
          <span
            class="max-w-56 truncate font-mono text-[11px] text-muted"
            data-testid="pane-cwd"
            title={tab.lastCwd}
          >
            {tab.lastCwd}
          </span>
        {/if}
        {#if !rect}
          <span class="min-w-0 flex-1" aria-hidden="true"></span>
        {/if}
        {#if hasCommandBlocks}
          <div class="flex shrink-0 items-center gap-0.5" role="group" aria-label="Command block actions">
            <button
              type="button"
              class="btn-icon btn-icon-sm size-6"
              aria-label="Previous command block"
              title="Previous command (Alt+Up)"
              onclick={() => navigateCommandBlock(tab.id, "up")}
            >
              <ChevronUp size={12} aria-hidden="true" />
            </button>
            <button
              type="button"
              class="btn-icon btn-icon-sm size-6"
              aria-label="Next command block"
              title="Next command (Alt+Down)"
              onclick={() => navigateCommandBlock(tab.id, "down")}
            >
              <ChevronDown size={12} aria-hidden="true" />
            </button>
            <button
              type="button"
              class="btn-icon btn-icon-sm size-6"
              aria-label="Copy last command"
              title="Copy last command"
              onclick={() => copyLastCommand(tab.id)}
            >
              <Copy size={12} aria-hidden="true" />
            </button>
            <button
              type="button"
              class="btn-icon btn-icon-sm size-6"
              aria-label="Copy last output"
              title="Copy last output"
              onclick={() => copyLastOutput(tab.id)}
            >
              <FileText size={12} aria-hidden="true" />
            </button>
            <button
              type="button"
              class="btn-icon btn-icon-sm size-6"
              aria-label="Save last command as snippet"
              title="Save last command as snippet"
              onclick={() => saveLastCommandAsSnippet(tab.id)}
            >
              <BookmarkPlus size={12} aria-hidden="true" />
            </button>
          </div>
        {/if}
        {#if canBrowseFiles}
          <button
            type="button"
            class="btn-icon btn-icon-sm h-6 gap-1 px-1.5 text-[11px] text-secondary hover:text-primary"
            aria-label="Browse files here"
            title="Browse files here ({tab.lastCwd ?? '~'})"
            onclick={() => browseFilesForTab(tab.id)}
          >
            <FolderOpen size={12} aria-hidden="true" />
            {#if !rect}
              <span class="hidden sm:inline">Browse files here</span>
            {/if}
          </button>
        {/if}
        {#if tab.triggerAlert}
          <button
            type="button"
            class="inline-flex items-center gap-1 rounded bg-warning/15 px-1.5 py-0.5 text-[11px] font-medium text-warning"
            title="Dismiss output trigger alert"
            onclick={() => dismissTriggerAlert(tab.id)}
          >
            <Bell size={11} aria-hidden="true" />
            {tab.triggerAlert}
          </button>
        {/if}
        {#if rect}
          <button
            type="button"
            class="btn-icon btn-icon-sm size-6"
            aria-label="Remove {tab.name} from split"
            title="Remove from split (the session keeps running)"
            onclick={() => unsplitTab(tab.id)}
          >
            <Minimize2 size={12} />
          </button>
        {/if}
      </div>
    {/if}
    {#if tab.handoffContext}
      {@const handoff = tab.handoffContext}
      <div
        class="mb-2 flex shrink-0 flex-col gap-2 rounded-md border border-warning/40 bg-warning/10 px-3 py-2 text-xs text-primary"
        role="region"
        aria-label="Agent handoff context"
      >
        <div class="flex items-start gap-2">
          <Bot size={14} class="mt-0.5 shrink-0 text-warning" aria-hidden="true" />
          <div class="flex min-w-0 flex-1 flex-col gap-1">
            <div class="flex flex-wrap items-center gap-1.5">
              <span class="font-medium text-primary">
                Handoff from {handoff.agent || "AI agent"}
              </span>
              {#if handoff.cwd}
                <span class="inline-flex items-center gap-1 rounded bg-surface px-1.5 py-0.5 font-mono text-[11px] text-secondary" title={handoff.cwd}>
                  <FolderOpen size={11} aria-hidden="true" />
                  {handoff.cwd}
                </span>
              {/if}
            </div>
            <p class="m-0 text-xs leading-snug text-secondary">{handoff.summary}</p>
          </div>
          <button
            type="button"
            class="btn-icon btn-icon-sm shrink-0"
            aria-label="Dismiss handoff banner"
            title="Dismiss handoff banner"
            onclick={() => dismissTabHandoffContext(tab.id)}
          >
            <X size={13} />
          </button>
        </div>
        {#if handoff.suggestedCommand}
          <div class="flex flex-wrap items-center gap-1.5 pl-5">
            <input
              type="text"
              aria-label="Suggested handoff command"
              class="input input-mono h-7 min-w-0 flex-1 text-xs"
              bind:value={handoffCommandDraft}
              spellcheck="false"
              autocomplete="off"
              onkeydown={(e) => {
                if (e.key === "Enter") {
                  e.preventDefault();
                  void insertHandoffCommand();
                }
              }}
            />
            <button
              type="button"
              class="btn btn-secondary btn-sm"
              onclick={() => void insertHandoffCommand()}
              title="Type into terminal without pressing Enter"
            >
              <CornerDownLeft size={12} aria-hidden="true" />
              {handoff.prefilled ? "Insert again" : "Insert command"}
            </button>
            <button
              type="button"
              class="btn-icon btn-icon-sm"
              aria-label="Copy suggested command"
              title="Copy suggested command"
              onclick={copyHandoffCommand}
            >
              {#if handoffCopied}
                <Check size={12} class="text-success" />
              {:else}
                <Copy size={12} />
              {/if}
            </button>
            <span class="w-full text-[11px] text-muted">
              Not auto-executed. Inserting types the command into the prompt without pressing Enter.
            </span>
          </div>
        {/if}
      </div>
    {/if}
    {#if tab.status === "connecting"}
      <div
        class="mb-2 flex shrink-0 items-center gap-2 rounded-md border border-border bg-surface px-3 py-1.5 text-sm text-secondary"
        role="status"
      >
        <span class="spinner size-3" aria-hidden="true"></span>
        <span class="min-w-0 flex-1 truncate">
          Connecting to {target}{tab.conn?.bastion ? ` via ${tab.conn.bastion}` : ""}…
          <span class="tabular-nums text-muted">{elapsed}</span>
        </span>
        <button type="button" class="btn btn-ghost btn-sm" onclick={() => cancelConnect(tab.id)}>
          Cancel
          <kbd class="kbd">{CANCEL_KEY}</kbd>
        </button>
      </div>
    {/if}
    {#if tab.status === "exited" && tab.disconnectedUnexpectedly}
      <div
        class="mb-2 flex shrink-0 flex-wrap items-center gap-2 rounded-md border border-warning/40 bg-warning/10 px-3 py-1.5 text-sm text-primary"
        role="status"
      >
        <TriangleAlert size={14} class="shrink-0 text-warning" aria-hidden="true" />
        <span class="min-w-0 flex-1">
          Session disconnected from {target}.{usesBastionOrKrb
            ? " Kerberos ticket and bastion route will be checked before reconnecting."
            : ""}
        </span>
        <button type="button" class="btn btn-primary btn-sm" onclick={() => retryConnect(tab.id)}>
          <RefreshCw size={12} aria-hidden="true" />
          Reconnect
        </button>
        <button type="button" class="btn btn-ghost btn-sm" onclick={() => disconnectTab(tab.id)}>
          Close tab
        </button>
      </div>
    {/if}
    {#if dragOverFiles}
      <div
        class="pointer-events-none mb-2 flex shrink-0 items-center gap-2 rounded-md border border-dashed border-accent bg-accent/10 px-3 py-2 text-xs text-primary"
      >
        <FolderUp size={14} class="shrink-0 text-accent" aria-hidden="true" />
        <span>Drop files to transfer to {tab.name} ({tab.remoteCwd ?? "~"})</span>
      </div>
    {/if}
    {#if droppedFileNames.length > 0}
      <div
        class="mb-2 flex shrink-0 flex-wrap items-center gap-2 rounded-md border border-border bg-surface px-3 py-1.5 text-xs text-primary"
        role="region"
        aria-label="Confirm file transfer"
      >
        <FolderUp size={14} class="shrink-0 text-accent" aria-hidden="true" />
        <span class="min-w-0 flex-1">
          Transfer {droppedFileNames.length === 1 ? droppedFileNames[0] : `${droppedFileNames.length} files`} to
          <code class="font-mono">{tab.name}:{dropRemoteDir}</code>
          {#if tab.conn?.bastion}
            <span class="text-muted"> · via bastion ({tab.conn.bastion})</span>
          {/if}
        </span>
        <input
          type="text"
          aria-label="Remote target directory"
          class="h-6 w-36 rounded border border-border bg-surface-raised px-1.5 font-mono text-xs text-primary"
          bind:value={dropRemoteDir}
        />
        <button type="button" class="btn btn-primary btn-sm" onclick={openFilesForHost} disabled={!tab.conn}>
          Open Files
        </button>
        <button type="button" class="btn btn-ghost btn-sm" onclick={() => (droppedFileNames = [])}>
          Dismiss
        </button>
      </div>
    {/if}
    <div id="terminal-{tab.id}" class="min-h-0 w-full flex-1"></div>
  </div>

  {#if tab.status === "error" && tab.failure}
    <div class="absolute inset-0 z-10 flex items-center justify-center overflow-y-auto bg-surface-terminal p-6">
      <div class="panel flex w-full max-w-lg flex-col gap-4 p-5" role="alert">
        <div class="flex items-start gap-3">
          <TriangleAlert size={18} class="mt-0.5 shrink-0 text-error" aria-hidden="true" />
          <div class="flex min-w-0 flex-col gap-1">
            <h2 class="m-0 text-base font-semibold text-primary">
              {tab.failure.title}
            </h2>
            <p class="m-0 text-sm text-secondary">
              Couldn't connect to {target}. {tab.failure.hint}
            </p>
          </div>
        </div>
        {#if tab.failure.detail}
          <pre
            class="m-0 max-h-40 select-text overflow-auto whitespace-pre-wrap break-words rounded-md border border-border bg-surface p-2.5 font-mono text-xs text-secondary">{tab.failure.detail}</pre>
        {/if}
        <div class="flex flex-wrap items-center gap-2">
          <button type="button" class="btn btn-primary" onclick={() => retryConnect(tab.id)} use:focusOnShow>
            Retry
          </button>
          <button type="button" class="btn btn-secondary" onclick={editHost} disabled={!tab.conn}>Edit host</button>
          <button type="button" class="btn btn-ghost ml-auto" onclick={() => disconnectTab(tab.id)}>
            Close tab
          </button>
        </div>
        <p class="m-0 text-xs text-muted">
          CLI: <code class="select-text">{CONNECT_CLI.replace("<host>", tab.connectionName)}</code>
        </p>
      </div>
    </div>
  {/if}
</div>

<style>
  .split-pane {
    outline: 1px solid var(--color-border);
    outline-offset: -1px;
  }
  .split-pane-focused {
    outline-color: color-mix(in srgb, var(--color-accent) 60%, transparent);
  }
  .split-pane-broadcast {
    outline: 2px solid var(--color-warning);
    outline-offset: -2px;
  }
</style>
