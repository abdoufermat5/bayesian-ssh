<script lang="ts" module>
  import type { SourceFilterValue } from "$lib/components/hosts/SourceBadge.svelte";

  // Kept across remounts (switching views), like the tag filter in appState.
  let sourceFilter = $state<SourceFilterValue>("all");
</script>

<script lang="ts">
  import type { Component } from "svelte";
  import {
    ArrowLeftRight,
    BookOpen,
    Plus,
    Search,
    SquareTerminal,
    Upload,
    X,
  } from "lucide-svelte";
  import { invoke } from "@tauri-apps/api/core";
  import type { Connection, Prediction } from "$lib/types";
  import { GLOBAL_SHORTCUTS, HOST_SHORTCUTS } from "$lib/shortcuts";
  import { toSshCommand } from "$lib/utils/sshCommand";
  import { sessionsByHost } from "$lib/utils/host-sessions";
  import { notify } from "$lib/stores/notifications.svelte";
  import { appState } from "$lib/stores/appState.svelte";
  import { requestFilesHost } from "$lib/stores/filesHost.svelte";
  import { getActiveTunnelCount, isTunnelsDrawerOpen } from "$lib/stores/tunnels.svelte";
  import TagFilter from "./hosts/TagFilter.svelte";
  import CustomSelect from "$lib/components/ui/CustomSelect.svelte";
  import {
    loadSourceIndex,
    matchesSource,
    sourceOf,
    type SourceInfo,
  } from "$lib/components/hosts/SourceBadge.svelte";
  import SourceFilter from "$lib/components/hosts/SourceFilter.svelte";
  import HostContextMenu from "./hosts/HostContextMenu.svelte";
  import HostsTable from "./hosts/HostsTable.svelte";
  import SuggestedHostsBar from "./hosts/SuggestedHostsBar.svelte";
  import {
    buildGridHelp,
    hostKeysActive,
    matchesCombo,
    SORT_OPTIONS,
    type SortKey,
  } from "./hosts/hostsHelpers";

  interface Props {
    connections: Connection[];
    selectedHostIndex: number;
    copiedId: string | null;
    justDuplicatedId: string | null;
    timezone: string;
    searchQuery?: string;
    selectedTag?: string | null;
    allTags: string[];
    /** Compact header bar when mounted inside TerminalsView's pinned Hosts tab. */
    compact?: boolean;
    onSelectHost: (index: number) => void;
    /** Without `newTab`, an open session to the same host is brought forward. */
    onConnect: (conn: Connection, options?: { newTab?: boolean }) => void | Promise<void>;
    onEdit: (conn: Connection) => void;
    onDelete: (conn: Connection) => void;
    onDuplicate: (conn: Connection) => void;
    onCopyCommand: (text: string, id: string) => void;
    onAddHost: () => void;
    onImportSshConfig: () => void;
    onOpenBatchExec: () => void;
    onOpenUpload: () => void;
    onOpenTunnels?: (connectionId?: string) => void;
    snippetsOpen?: boolean;
    onToggleSnippets?: () => void;
  }

  let {
    connections,
    selectedHostIndex,
    justDuplicatedId,
    timezone,
    searchQuery = $bindable(""),
    selectedTag = $bindable(null),
    allTags,
    compact = false,
    onSelectHost,
    onConnect,
    onEdit,
    onDelete,
    onDuplicate,
    onCopyCommand,
    onAddHost,
    onImportSshConfig,
    onOpenBatchExec,
    onOpenUpload,
    onOpenTunnels,
    snippetsOpen = false,
    onToggleSnippets,
  }: Props = $props();

  /** Below this width the tags cell shows one tag and "+N". */
  const WIDE_MIN_PX = 1180;

  let connectingHostId = $state<string | null>(null);
  let sortBy = $state<SortKey>("bayesian");
  let suggestions = $state.raw<Prediction[]>([]);
  let shareTarget = $state.raw<Connection | null>(null);
  let whyTarget = $state<{ conn: Connection; anchor?: HTMLElement | null } | null>(null);
  let contextMenu = $state<{ conn: Connection; x: number; y: number } | null>(null);
  let hostsTable = $state<ReturnType<typeof HostsTable>>();
  let innerWidth = $state(typeof window === "undefined" ? 1280 : window.innerWidth);
  // Re-render relative timestamps once a minute, not per frame.
  let now = $state(Date.now());

  const tagLimit = $derived(innerWidth < WIDE_MIN_PX ? 1 : 2);
  const showFiles = $derived(appState.settings.enable_sftp !== false);

  $effect(() => {
    const timer = setInterval(() => (now = Date.now()), 60_000);
    return () => clearInterval(timer);
  });

  $effect(() => {
    void appState.allConnections;
    let cancelled = false;
    invoke<Prediction[]>("predict_connections", { limit: 3 })
      .then((list) => {
        if (!cancelled) {
          suggestions = (list ?? []).filter((p) => p.breakdown.total_w > 0 || Boolean(p.connection.last_used));
        }
      })
      .catch(() => {
        if (!cancelled) suggestions = [];
      });
    return () => {
      cancelled = true;
    };
  });

  // ---- Provenance (inventory sources, teams) -------------------------
  // Only fetched when some host actually comes from an inventory source.
  let sourceIndex = $state.raw<Record<string, SourceInfo>>({});
  const hasSyncedHosts = $derived(connections.some((c) => c.source_id));
  const hasAnySyncedHosts = $derived(appState.allConnections.some((c) => c.source_id));

  $effect(() => {
    if (!hasAnySyncedHosts) return;
    void appState.allConnections;
    let cancelled = false;
    loadSourceIndex().then((index) => {
      if (!cancelled) sourceIndex = index;
    });
    return () => {
      cancelled = true;
    };
  });

  /** Sources that have hosts in this list, teams first, then by name. */
  const filterSources = $derived.by(() => {
    const ids = new Set(connections.map((c) => c.source_id).filter((id): id is string => Boolean(id)));
    return [...ids]
      .map((id) => sourceOf(id, sourceIndex) as SourceInfo)
      .sort((a, b) => Number(b.kind === "team") - Number(a.kind === "team") || a.name.localeCompare(b.name));
  });

  const sourceCounts = $derived.by(() => {
    const counts: Record<string, number> = { all: connections.length, local: 0 };
    for (const c of connections) {
      const key = c.source_id || "local";
      counts[key] = (counts[key] ?? 0) + 1;
    }
    return counts;
  });

  // A deleted source can't stay selected, nor can a filter whose chips are gone.
  $effect(() => {
    if (sourceFilter === "all") return;
    const sourceGone =
      sourceFilter !== "local" && Object.keys(sourceIndex).length > 0 && !(sourceFilter in sourceIndex);
    const noSources = !hasSyncedHosts && !searchQuery.trim() && !selectedTag;
    if (sourceGone || noSources) sourceFilter = "all";
  });

  // One pass over the open tabs: every row looks its host up in this map
  // instead of each scanning every tab.
  const sessions = $derived(sessionsByHost());

  function teamNameOf(conn: Connection): string | null {
    const source = sourceOf(conn.source_id, sourceIndex);
    return source?.kind === "team" ? source.name : null;
  }

  async function handleConnectHost(conn: Connection, newTab = false) {
    connectingHostId = conn.id;
    try {
      await onConnect(conn, { newTab });
    } finally {
      connectingHostId = null;
    }
  }

  function openFiles(conn: Connection) {
    if (!showFiles) {
      notify("Files is turned off in Settings (Terminal & files)", "info");
      return;
    }
    requestFilesHost(conn.id);
    appState.handleTabChange("sftp");
  }

  // The backend already applies search + tag filters (Bayesian ranking);
  // the source filter is local, and the view only re-sorts when a
  // non-default order is chosen.
  const rows = $derived.by(() => {
    const list = connections
      .map((conn, originalIndex) => ({ conn, originalIndex }))
      .filter(({ conn }) => matchesSource(conn.source_id, sourceFilter));
    if (sortBy === "name") list.sort((a, b) => a.conn.name.localeCompare(b.conn.name));
    else if (sortBy === "recent") list.sort((a, b) => (b.conn.last_used ?? "").localeCompare(a.conn.last_used ?? ""));
    else if (sortBy === "host") list.sort((a, b) => a.conn.host.localeCompare(b.conn.host));
    return list;
  });

  const hasFilters = $derived(Boolean(searchQuery.trim() || selectedTag || sourceFilter !== "all"));
  const isTrulyEmpty = $derived(connections.length === 0 && !hasFilters);
  const selectedId = $derived(connections[selectedHostIndex]?.id ?? null);

  function clearFilters() {
    searchQuery = "";
    selectedTag = null;
    sourceFilter = "all";
  }

  function selectedDisplayIndex() {
    return rows.findIndex(({ originalIndex }) => originalIndex === selectedHostIndex);
  }

  function moveSelection(delta: 1 | -1) {
    if (rows.length === 0) return;
    const current = selectedDisplayIndex();
    const next =
      current === -1
        ? delta > 0
          ? 0
          : rows.length - 1
        : Math.min(Math.max(current + delta, 0), rows.length - 1);
    onSelectHost(rows[next].originalIndex);
    hostsTable?.scrollRowIntoView(next);
    void hostsTable?.focusRow(rows[next].conn.id);
  }

  function runHostVerb(id: string, conn: Connection) {
    switch (id) {
      case "host-connect":
        void handleConnectHost(conn);
        break;
      case "host-connect-tab":
        void handleConnectHost(conn, true);
        break;
      case "host-files":
        openFiles(conn);
        break;
      case "host-copy":
        onCopyCommand(toSshCommand(conn), conn.id);
        break;
      case "host-edit":
        onEdit(conn);
        break;
      case "host-share":
        shareTarget = conn;
        break;
      case "host-delete":
        onDelete(conn);
        break;
    }
  }

  function onWindowKeydown(e: KeyboardEvent) {
    if (e.defaultPrevented || rows.length === 0 || !hostKeysActive()) return;
    const shortcut = HOST_SHORTCUTS.find((s) => s.combos.some((c) => matchesCombo(e, c)));
    if (!shortcut) return;

    if (shortcut.id === "host-move") {
      e.preventDefault();
      moveSelection(e.key === "ArrowDown" || e.key.toLowerCase() === "j" ? 1 : -1);
      return;
    }

    const index = selectedDisplayIndex();
    if (index === -1) return;
    if (shortcut.id === "host-connect" || shortcut.id === "host-connect-tab") {
      if (connectingHostId !== null) return;
    }
    e.preventDefault();
    runHostVerb(shortcut.id, rows[index].conn);
  }

  function openRowContextMenu(e: MouseEvent, conn: Connection, originalIndex: number) {
    e.preventDefault();
    onSelectHost(originalIndex);
    contextMenu = { conn, x: e.clientX, y: e.clientY };
  }

  function closeContextMenu() {
    const id = contextMenu?.conn.id;
    contextMenu = null;
    if (id) void hostsTable?.focusRow(id);
  }

  function runContextAction(action: (conn: Connection) => void, restoreFocus = false) {
    // Capture `conn` before clearing `contextMenu`: Svelte 5 `{@const}` reads
    // lazily through `contextMenu`, so reading it after nulling would throw.
    const conn = contextMenu?.conn;
    contextMenu = null;
    if (!conn) return;
    if (restoreFocus) void hostsTable?.focusRow(conn.id);
    action(conn);
  }

  const gridHelp = buildGridHelp();
  const newHostKeys = GLOBAL_SHORTCUTS.find((s) => s.id === "new-host")?.combos[0].join("+") ?? "";
  const filterKeys = GLOBAL_SHORTCUTS.find((s) => s.id === "filter")?.combos[0].join("+") ?? "";
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  let ShareToTeamModalComp = $state.raw<Component<any> | null>(null);
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  let WhyRankPopoverComp = $state.raw<Component<any> | null>(null);

  $effect(() => {
    if (shareTarget && !ShareToTeamModalComp) {
      void import("$lib/components/modals/ShareToTeamModal.svelte").then((m) => {
        ShareToTeamModalComp = m.default;
      });
    }
  });

  $effect(() => {
    if (whyTarget && !WhyRankPopoverComp) {
      void import("$lib/components/hosts/WhyRankPopover.svelte").then((m) => {
        WhyRankPopoverComp = m.default;
      });
    }
  });
</script>

<svelte:window onkeydown={onWindowKeydown} bind:innerWidth />

<div class="view select-none" class:is-compact={compact}>
  <header class="view-header" class:view-header-compact={compact}>
    <div class="flex min-w-0 items-baseline gap-2.5">
      <h1 class="view-title" class:view-title-compact={compact}>Hosts</h1>
      <span
        class="font-mono text-sm tabular-nums text-muted"
        title={hasFilters ? `${rows.length} of ${connections.length} hosts match the current filter` : undefined}
      >
        {String(rows.length).padStart(2, "0")}
      </span>
    </div>
    <div class="view-actions">
      {#if onOpenTunnels}
        {@const activeTunnels = getActiveTunnelCount()}
        <button
          type="button"
          class="btn btn-ghost {isTunnelsDrawerOpen() ? 'bg-surface-hover text-primary' : ''}"
          class:btn-sm={compact}
          aria-expanded={isTunnelsDrawerOpen()}
          onclick={() => onOpenTunnels()}
          title="Open managed SSH tunnels drawer"
        >
          <ArrowLeftRight size={14} />
          Tunnels
          {#if activeTunnels > 0}
            <span class="count">{activeTunnels}</span>
          {/if}
        </button>
      {/if}
      {#if onToggleSnippets}
        <button
          type="button"
          class="btn {snippetsOpen ? 'btn-secondary' : 'btn-ghost'}"
          class:btn-sm={compact}
          aria-pressed={snippetsOpen}
          onclick={onToggleSnippets}
          title="Toggle snippets and runbooks drawer"
        >
          <BookOpen size={14} />
          Snippets
        </button>
      {/if}
      <button
        type="button"
        class="btn btn-ghost"
        class:btn-sm={compact}
        onclick={onOpenBatchExec}
        disabled={connections.length === 0}
        title="Run a command on several hosts"
      >
        <SquareTerminal size={14} />
        Batch run
      </button>
      <button
        type="button"
        class="btn btn-ghost"
        class:btn-sm={compact}
        onclick={onOpenUpload}
        disabled={connections.length === 0}
        title="Upload files to several hosts"
      >
        <Upload size={14} />
        Upload files
      </button>
      {#if !isTrulyEmpty}
        <button
          type="button"
          class="btn btn-primary"
          class:btn-sm={compact}
          onclick={onAddHost}
          title="New host ({newHostKeys})"
        >
          <Plus size={15} />
          New host
        </button>
      {/if}
    </div>
  </header>

  {#if !isTrulyEmpty}
    <div class="view-toolbar">
      <label class="search-box w-64 lg:w-80">
        <Search size={14} class="shrink-0" />
        <input
          type="text"
          class="search-input"
          placeholder="Filter hosts"
          bind:value={searchQuery}
          spellcheck="false"
          autocomplete="off"
        />
        {#if searchQuery}
          <button
            type="button"
            class="btn-icon btn-icon-sm -mr-1"
            onclick={() => (searchQuery = "")}
            aria-label="Clear filter"
          >
            <X size={13} />
          </button>
        {:else}
          <kbd class="kbd">{filterKeys}</kbd>
        {/if}
      </label>

      {#if allTags.length > 0}
        <TagFilter tags={allTags} selected={selectedTag} onSelect={(tag) => (selectedTag = tag)} />
      {:else}
        <div class="flex-1"></div>
      {/if}

      <div class="flex shrink-0 items-center gap-2">
        <div class="w-[168px]">
          <CustomSelect
            label="Sort"
            options={SORT_OPTIONS}
            value={sortBy}
            onChange={(v) => (sortBy = v as SortKey)}
          />
        </div>
      </div>
    </div>
  {/if}

  {#if hasSyncedHosts || sourceFilter !== "all"}
    <div class="view-subbar flex shrink-0 px-6 pb-3">
      <SourceFilter
        sources={filterSources}
        value={sourceFilter}
        counts={sourceCounts}
        onChange={(v) => (sourceFilter = v)}
      />
    </div>
  {/if}

  {#if !hasFilters && suggestions.length > 0}
    <SuggestedHostsBar
      {suggestions}
      {now}
      disabled={connectingHostId !== null}
      {compact}
      onConnect={(conn) => void handleConnectHost(conn)}
    />
  {/if}

  <p id="hosts-grid-help" class="sr-only">
    {gridHelp}.
  </p>

  <HostsTable
    bind:this={hostsTable}
    {rows}
    {hasFilters}
    {hasSyncedHosts}
    {selectedHostIndex}
    {selectedId}
    {justDuplicatedId}
    {connectingHostId}
    {showFiles}
    {tagLimit}
    {timezone}
    {now}
    {sessions}
    {sourceIndex}
    {onSelectHost}
    onMoveSelection={moveSelection}
    onClearFilters={clearFilters}
    {onImportSshConfig}
    {onAddHost}
    onBringSessionForward={(conn) => void onConnect(conn)}
    onConnectHost={(conn) => void handleConnectHost(conn)}
    onOpenFiles={openFiles}
    {onCopyCommand}
    {onOpenTunnels}
    {onEdit}
    {onDuplicate}
    onWhyRank={(conn, anchor) => (whyTarget = { conn, anchor })}
    onShare={(conn) => (shareTarget = conn)}
    {onDelete}
    onOpenContextMenu={openRowContextMenu}
  />
</div>

{#if contextMenu}
  {@const conn = contextMenu.conn}
  <HostContextMenu
    {conn}
    x={contextMenu.x}
    y={contextMenu.y}
    connectingDisabled={connectingHostId !== null}
    {showFiles}
    teamName={teamNameOf(conn)}
    onClose={closeContextMenu}
    onConnect={() => runContextAction((target) => void handleConnectHost(target))}
    onFiles={() => runContextAction((target) => openFiles(target))}
    onCopy={() => runContextAction((target) => onCopyCommand(toSshCommand(target), target.id), true)}
    onEdit={() => runContextAction((target) => onEdit(target))}
    onDuplicate={() => runContextAction((target) => onDuplicate(target))}
    onWhyRank={() => runContextAction((target) => (whyTarget = { conn: target, anchor: null }))}
    onShare={() => runContextAction((target) => (shareTarget = target))}
    onDelete={() => runContextAction((target) => onDelete(target))}
  />
{/if}

{#if shareTarget && ShareToTeamModalComp}
  {@const ShareToTeamModal = ShareToTeamModalComp}
  <ShareToTeamModal
    connection={shareTarget}
    onClose={() => (shareTarget = null)}
    onShared={() => void appState.reloadConnectionsAfterMutation()}
    onOpenTeams={() => appState.handleTabChange("teams")}
  />
{/if}

{#if whyTarget && WhyRankPopoverComp}
  {@const WhyRankPopover = WhyRankPopoverComp}
  <WhyRankPopover
    connection={whyTarget.conn}
    anchor={whyTarget?.anchor ?? null}
    query={searchQuery.trim() || null}
    onClose={() => (whyTarget = null)}
  />
{/if}

<style>
  .view-header-compact {
    height: 40px;
    border-bottom-color: var(--color-border-subtle);
  }
  .view-title-compact {
    font-size: 1rem;
    line-height: 1.25rem;
  }
  .view.is-compact :global(.view-toolbar) {
    padding-top: 0.5rem;
    padding-bottom: 0.5rem;
  }
</style>
