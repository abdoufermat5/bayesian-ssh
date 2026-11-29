<script lang="ts">
  import { tick } from "svelte";
  import { Download, Plus, Server } from "lucide-svelte";
  import type { Connection } from "$lib/types";
  import { routeBadgesForConnection } from "$lib/utils/cloud-route";
  import { toSshCommand } from "$lib/utils/sshCommand";
  import { formatDateTime, formatRelative } from "$lib/utils/timezone";
  import { IDLE_HOST_SESSION, type HostSessionState } from "$lib/utils/host-sessions";
  import SourceBadge, { sourceOf, type SourceInfo } from "$lib/components/hosts/SourceBadge.svelte";
  import TagList from "$lib/components/hosts/TagList.svelte";
  import HostActions from "$lib/components/hosts/HostActions.svelte";
  import { lampClass, rowControls, sessionLabel, type HostRow } from "./hostsHelpers";

  interface Props {
    rows: HostRow[];
    hasFilters: boolean;
    hasSyncedHosts: boolean;
    selectedHostIndex: number;
    selectedId: string | null;
    justDuplicatedId: string | null;
    connectingHostId: string | null;
    showFiles: boolean;
    tagLimit: number;
    timezone: string;
    now: number;
    sessions: Map<string, HostSessionState>;
    sourceIndex: Record<string, SourceInfo>;
    onSelectHost: (index: number) => void;
    onMoveSelection: (delta: 1 | -1) => void;
    onClearFilters: () => void;
    onImportSshConfig: () => void;
    onAddHost: () => void;
    onBringSessionForward: (conn: Connection) => void;
    onConnectHost: (conn: Connection) => void;
    onOpenFiles: (conn: Connection) => void;
    onCopyCommand: (text: string, id: string) => void;
    onOpenTunnels?: (connectionId?: string) => void;
    onEdit: (conn: Connection) => void;
    onDuplicate: (conn: Connection) => void;
    onWhyRank: (conn: Connection, anchor: HTMLElement | null) => void;
    onShare: (conn: Connection) => void;
    onDelete: (conn: Connection) => void;
    onOpenContextMenu: (e: MouseEvent, conn: Connection, originalIndex: number) => void;
  }

  let {
    rows,
    hasFilters,
    hasSyncedHosts,
    selectedHostIndex,
    selectedId,
    justDuplicatedId,
    connectingHostId,
    showFiles,
    tagLimit,
    timezone,
    now,
    sessions,
    sourceIndex,
    onSelectHost,
    onMoveSelection,
    onClearFilters,
    onImportSshConfig,
    onAddHost,
    onBringSessionForward,
    onConnectHost,
    onOpenFiles,
    onCopyCommand,
    onOpenTunnels,
    onEdit,
    onDuplicate,
    onWhyRank,
    onShare,
    onDelete,
    onOpenContextMenu,
  }: Props = $props();

  const columnCount = $derived(hasSyncedHosts ? 7 : 6);

  // ---- Windowed rendering -------------------------------------------
  // Rendering every host row is O(n) DOM, so the list only mounts the rows
  // in view plus an overscan; spacer rows keep the scroll height.
  const OVERSCAN = 12;
  /** Table border + sticky header height above the first row. */
  const tableTop = 37;

  let bodyEl = $state<HTMLDivElement>();
  let tableEl = $state<HTMLTableElement>();
  let scrollTop = $state(0);
  let viewportH = $state(800);
  let rowH = $state(40);

  $effect(() => {
    const el = bodyEl;
    if (!el) return;
    const ro = new ResizeObserver(() => (viewportH = el.clientHeight));
    ro.observe(el);
    return () => ro.disconnect();
  });

  // Clamp to the current list: after a filter shrinks it, scrollTop is stale
  // until the browser clamps it and fires `scroll`, and the window must not
  // point past the end in between.
  const windowSize = $derived(Math.ceil(viewportH / rowH) + 2 * OVERSCAN);
  const windowStart = $derived(
    Math.min(
      Math.max(0, Math.floor((scrollTop - tableTop) / rowH) - OVERSCAN),
      Math.max(0, rows.length - windowSize),
    ),
  );
  const windowEnd = $derived(Math.min(rows.length, windowStart + windowSize));
  const visibleRows = $derived(rows.slice(windowStart, windowEnd));

  // Measure the real row height whenever the mounted rows change
  // (density, font size and zoom dependent); spacer math relies on it.
  $effect(() => {
    void visibleRows.length;
    const first = tableEl?.querySelector<HTMLTableRowElement>("tbody tr[data-host-row]");
    if (first && first.offsetHeight > 0 && first.offsetHeight !== rowH) rowH = first.offsetHeight;
  });

  /** The row that takes Tab: the selection when it is mounted, else the first mounted one. */
  const tabStopId = $derived.by(() => {
    if (selectedId && visibleRows.some((r) => r.conn.id === selectedId)) return selectedId;
    return visibleRows[0]?.conn.id ?? null;
  });

  /** Keep the keyboard selection visible; works for rows not yet mounted. */
  export function scrollRowIntoView(displayIndex: number) {
    const el = bodyEl;
    if (!el) return;
    const top = tableTop + displayIndex * rowH;
    if (top < el.scrollTop + 36) el.scrollTop = top - 36;
    else if (top + rowH > el.scrollTop + el.clientHeight) el.scrollTop = top + rowH - el.clientHeight;
    // Mount the target row now rather than on the next scroll event.
    scrollTop = el.scrollTop;
  }

  export async function focusRow(id: string) {
    await tick();
    const row = bodyEl?.querySelector<HTMLElement>(`[data-host-focus][data-host-id="${CSS.escape(id)}"]`);
    row?.focus({ preventScroll: true });
  }

  function onBodyScroll() {
    if (!bodyEl) return;
    scrollTop = bodyEl.scrollTop;
  }

  function teamNameOf(conn: Connection): string | null {
    const source = sourceOf(conn.source_id, sourceIndex);
    return source?.kind === "team" ? source.name : null;
  }

  function lastUsedLabel(conn: Connection) {
    void now;
    return conn.last_used ? formatRelative(conn.last_used) : "Never";
  }

  /** ←/→ between a row and its actions, ↑/↓ out of an action, Esc back to the row. */
  function onGridKeydown(e: KeyboardEvent) {
    if (e.defaultPrevented || e.altKey || e.ctrlKey || e.metaKey) return;
    const target = e.target as HTMLElement;
    if (target.closest('[role="menu"], [role="dialog"]')) return;
    const row = target.closest<HTMLElement>("[data-host-focus]");
    if (!row) return;
    const controls = rowControls(row);

    if (target === row) {
      if (e.key === "ArrowRight" && controls.length) {
        e.preventDefault();
        controls[0].focus();
      }
      return;
    }

    const i = controls.indexOf(target);
    if (i === -1) return;
    if (e.key === "ArrowRight") {
      e.preventDefault();
      controls[Math.min(i + 1, controls.length - 1)].focus();
    } else if (e.key === "ArrowLeft") {
      e.preventDefault();
      (i === 0 ? row : controls[i - 1]).focus();
    } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      onMoveSelection(e.key === "ArrowDown" ? 1 : -1);
    } else if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      row.focus();
    }
  }

  function onRowFocusIn(originalIndex: number) {
    if (selectedHostIndex !== originalIndex) onSelectHost(originalIndex);
  }

  function selectRow(originalIndex: number, e: MouseEvent) {
    onSelectHost(originalIndex);
    // Clicks on the row itself make it the focused tab stop; clicks on its
    // buttons keep focus where the browser put it.
    const row = e.currentTarget as HTMLElement;
    if (!(e.target as HTMLElement).closest("button")) row.focus({ preventScroll: true });
  }
</script>

{#snippet kindBadges(conn: Connection)}
  {#each routeBadgesForConnection(conn) as badge (badge.kind)}
    <span
      class="badge badge-mono {badge.tone === 'accent' ? 'badge-accent' : 'badge-neutral'}"
      data-route-badge={badge.kind}
      title={badge.tooltip}
    >
      {badge.label}
    </span>
  {/each}
  {#if conn.pending_change}
    <span
      class="badge badge-warning badge-mono"
      title={`A team sync changed this host's route (${conn.pending_change.detected_at}). Confirm it before connecting.`}
    >
      Unconfirmed
    </span>
  {/if}
  {#if conn.stale_since}
    <span
      class="badge badge-warning badge-mono"
      title={`Missing from syncs since ${formatDateTime(conn.stale_since, timezone)}. Deleted only by a sync with --prune.`}
    >
      Stale · {formatRelative(conn.stale_since, now)}
    </span>
  {/if}
{/snippet}

{#snippet actions(conn: Connection)}
  <HostActions
    {conn}
    connecting={connectingHostId === conn.id}
    busy={connectingHostId !== null}
    {showFiles}
    teamName={teamNameOf(conn)}
    onConnect={() => onConnectHost(conn)}
    onFiles={() => onOpenFiles(conn)}
    onCopy={() => onCopyCommand(toSshCommand(conn), conn.id)}
    onTunnels={onOpenTunnels ? () => onOpenTunnels(conn.id) : undefined}
    onEdit={() => onEdit(conn)}
    onDuplicate={() => onDuplicate(conn)}
    onWhyRank={(anchor) => onWhyRank(conn, anchor ?? null)}
    onShare={() => onShare(conn)}
    onDelete={() => onDelete(conn)}
  />
{/snippet}

<div class="view-body" bind:this={bodyEl} onscroll={onBodyScroll}>
  {#if rows.length === 0}
    <div class="empty-state h-full">
      <div class="empty-state-icon"><Server size={18} /></div>
      {#if hasFilters}
        <div class="empty-state-title">No hosts match</div>
        <p class="empty-state-desc">Nothing matches the current filter. Try another term or clear it.</p>
        <div class="empty-state-action">
          <button type="button" class="btn btn-secondary" onclick={onClearFilters}>Clear filter</button>
        </div>
      {:else}
        <div class="empty-state-title">No hosts yet</div>
        <p class="empty-state-desc">
          Add a server to connect to, or import the hosts already defined in your OpenSSH config.
        </p>
        <div class="empty-state-action">
          <button type="button" class="btn btn-secondary" onclick={onImportSshConfig}>
            <Download size={14} />
            Import ~/.ssh/config
          </button>
          <button type="button" class="btn btn-primary" onclick={onAddHost}>
            <Plus size={15} />
            New host
          </button>
        </div>
      {/if}
    </div>
  {:else}
    <div class="table-wrap">
      <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
      <table
        class="data-table host-table table-fixed"
        class:has-synced={hasSyncedHosts}
        bind:this={tableEl}
        role="grid"
        aria-label="Hosts"
        aria-rowcount={rows.length + 1}
        aria-describedby="hosts-grid-help"
        onkeydown={onGridKeydown}
      >
        <thead>
          <tr aria-rowindex={1}>
            <th class="col-lamp"><span class="sr-only">Sessions</span></th>
            <th class="col-name">Name</th>
            <th class="col-address">Address</th>
            <th class="col-tags">Tags</th>
            {#if hasSyncedHosts}<th class="col-source">Source</th>{/if}
            <th class="col-used">Last used</th>
            <th class="col-actions"><span class="sr-only">Actions</span></th>
          </tr>
        </thead>
        <tbody>
          {#if windowStart > 0}
            <tr aria-hidden="true" style="height: {windowStart * rowH}px"><td colspan={columnCount} class="spacer"></td></tr>
          {/if}
          {#each visibleRows as { conn, originalIndex }, i (conn.id)}
            {@const session = sessions.get(conn.id) ?? IDLE_HOST_SESSION}
            {@const lampText = sessionLabel(session)}
            {@const selected = selectedHostIndex === originalIndex}
            <tr
              class="cursor-default {selected ? 'is-selected' : ''} {justDuplicatedId === conn.id ? 'animate-flash' : ''}"
              data-host-row
              data-host-focus
              data-host-id={conn.id}
              data-host-selected={selected}
              tabindex={tabStopId === conn.id ? 0 : -1}
              aria-rowindex={windowStart + i + 2}
              aria-selected={selected}
              aria-label="{conn.name}, {conn.user}@{conn.host}{conn.port !== 22 ? `:${conn.port}` : ''}"
              onclick={(e) => selectRow(originalIndex, e)}
              onfocusin={() => onRowFocusIn(originalIndex)}
              ondblclick={() => onConnectHost(conn)}
              oncontextmenu={(e) => onOpenContextMenu(e, conn, originalIndex)}
            >
              <td class="lamp-cell">
                {#if session.status === "live"}
                  <button
                    type="button"
                    class="lamp-button"
                    tabindex="-1"
                    title="{lampText} · bring session forward"
                    onclick={(e) => {
                      e.stopPropagation();
                      onBringSessionForward(conn);
                    }}
                    ondblclick={(e) => e.stopPropagation()}
                  >
                    <span class="lamp lamp-live" aria-hidden="true"></span>
                    {#if session.count > 1}<span class="lamp-count" aria-hidden="true">{session.count}</span>{/if}
                    <span class="sr-only">{lampText}</span>
                  </button>
                {:else}
                  <span class="lamp-slot" title={lampText}>
                    <span class="lamp {lampClass(session)}" aria-hidden="true"></span>
                    {#if session.count > 1}<span class="lamp-count" aria-hidden="true">{session.count}</span>{/if}
                    <span class="sr-only">{lampText}</span>
                  </span>
                {/if}
              </td>
              <td>
                <div class="flex min-w-0 items-center gap-2.5">
                  <span class="truncate font-medium {conn.stale_since ? 'text-muted' : 'text-primary'}" title={conn.name}>{conn.name}</span>
                  {@render kindBadges(conn)}
                </div>
              </td>
              <td>
                <div class="flex min-w-0 items-center gap-2">
                  <span class="truncate font-mono text-xs" title={`${conn.user}@${conn.host}:${conn.port}`}>
                    <span class="text-muted">{conn.user}@</span>{conn.host}{#if conn.port !== 22}<span class="text-muted">:{conn.port}</span>{/if}
                  </span>
                </div>
              </td>
              <td>
                <TagList tags={conn.tags} limit={tagLimit} tabindex={-1} />
              </td>
              {#if hasSyncedHosts}
                <td>
                  <SourceBadge
                    source={sourceOf(conn.source_id, sourceIndex)}
                    detail={conn.external_id ? `id ${conn.external_id}` : undefined}
                  />
                </td>
              {/if}
              <td>
                <span
                  class="block truncate font-mono text-xs tabular-nums {conn.last_used ? 'text-secondary' : 'text-muted'}"
                  title={conn.last_used ? formatDateTime(conn.last_used, timezone) : undefined}
                >
                  {lastUsedLabel(conn)}
                </span>
              </td>
              <td class="actions-cell">
                <div class="row-actions">{@render actions(conn)}</div>
              </td>
            </tr>
          {/each}
          {#if windowEnd < rows.length}
            <tr aria-hidden="true" style="height: {(rows.length - windowEnd) * rowH}px"><td colspan={columnCount} class="spacer"></td></tr>
          {/if}
        </tbody>
      </table>
    </div>
  {/if}
</div>

<style>
  /* Balanced responsive widths for table-fixed: fixed utility columns plus
     proportional data columns so Name always keeps generous space at 900px,
     1180px, and 1440px. Rows follow the density setting (--row-height). */
  .host-table :global(tbody tr[data-host-row]) {
    height: var(--row-height, 40px);
  }
  .host-table :global(tbody tr[data-host-row] > td) {
    height: var(--row-height, 40px);
    padding-top: 0;
    padding-bottom: 0;
  }
  .host-table :global(td.spacer) {
    height: auto;
    padding: 0;
  }
  .col-lamp {
    width: 36px;
  }
  .col-name {
    width: auto;
  }
  .col-address {
    width: 30%;
  }
  .col-tags {
    width: 16%;
  }
  .col-source {
    width: 11%;
  }
  .col-used {
    width: 104px;
  }
  .col-actions {
    width: 108px;
  }
  .host-table.has-synced .col-address {
    width: 26%;
  }
  .host-table.has-synced .col-tags {
    width: 14%;
  }
  .host-table :global(th.col-lamp),
  .host-table :global(td.lamp-cell) {
    padding-left: 10px;
    padding-right: 2px;
  }
  .host-table :global(td.actions-cell) {
    padding-left: 4px;
    padding-right: 12px;
  }

  /* Patch-bay jack: the lamp itself is `.lamp` (components.css); the slot
     keeps every row's lamp on one baseline, and the live jack is a button
     that brings the session forward. */
  .lamp-slot {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 24px;
  }
  .lamp-button {
    display: inline-flex;
    min-width: 24px;
    height: 24px;
    align-items: center;
    gap: 4px;
    padding: 0 2px;
    border-radius: var(--radius-xs);
    cursor: pointer;
  }

  /* Actions stay visible while a row menu is open. */
  .row-actions:has(:global([aria-expanded="true"])) {
    opacity: 1;
  }

  /* Keyboard focus on a row: a ring drawn on its cells (outlines on table
     rows don't render in every engine). */
  .host-table :global(tr[data-host-focus]:focus) {
    outline: none;
  }
  .host-table :global(tr[data-host-focus]:focus-visible > td) {
    box-shadow:
      inset 0 2px 0 var(--color-border-focus),
      inset 0 -2px 0 var(--color-border-focus);
  }
  .host-table :global(tr[data-host-focus]:focus-visible > td:first-child) {
    box-shadow:
      inset 2px 0 0 var(--color-accent),
      inset 0 2px 0 var(--color-border-focus),
      inset 0 -2px 0 var(--color-border-focus);
  }
  .host-table :global(tr[data-host-focus]:focus-visible > td:last-child) {
    box-shadow:
      inset -2px 0 0 var(--color-border-focus),
      inset 0 2px 0 var(--color-border-focus),
      inset 0 -2px 0 var(--color-border-focus);
  }
</style>
