<script lang="ts">
  import {
    ArrowLeftRight,
    Check,
    Copy,
    Pencil,
    Play,
    Plus,
    ShieldAlert,
    Square,
    Trash2,
    X,
  } from "lucide-svelte";
  import type { Connection, Tunnel, TunnelKind } from "$lib/types";
  import ModalShell from "$lib/components/ui/ModalShell.svelte";
  import { notify } from "$lib/stores/notifications.svelte";
  import {
    closeTunnelsDrawer,
    copyTunnelEndpoint,
    deleteTunnel,
    getActiveTunnelCount,
    getTunnelState,
    getLeftoverTunnels,
    getTunnels,
    getTunnelsFilterConnectionId,
    tunnelOpenedIn,
    isNonLoopbackHost,
    isTunnelLive,
    isTunnelsLoading,
    requiresExposureWarning,
    saveTunnel,
    setTunnelsFilterConnectionId,
    startTunnel,
    stopTunnel,
    tunnelEndpoint,
    tunnelRouteSummary,
  } from "$lib/stores/tunnels.svelte";
  import { emptyTunnelForm, kindBadgeLabel, lampClass, statusText, tunnelToForm, validateTunnelDraft } from "$lib/utils/tunnels-form";

  interface Props {
    connections: Connection[];
  }

  let { connections }: Props = $props();

  const allTunnels = $derived(getTunnels());
  const leftoverTunnels = $derived(getLeftoverTunnels());
  const filterConnId = $derived(getTunnelsFilterConnectionId());
  const activeCount = $derived(getActiveTunnelCount());
  const loading = $derived(isTunnelsLoading());

  const connectionById = $derived.by(() => {
    const map = new Map<string, Connection>();
    for (const c of connections) map.set(c.id, c);
    return map;
  });

  const filteredConnection = $derived(
    filterConnId ? (connectionById.get(filterConnId) ?? null) : null,
  );

  const visibleTunnels = $derived(
    filterConnId ? allTunnels.filter((t) => t.connection_id === filterConnId) : allTunnels,
  );

  // Create / edit form state
  let showForm = $state(false);
  let editingId = $state<string | null>(null);
  let formName = $state("");
  let formConnectionId = $state("");
  let formKind = $state<TunnelKind>("local");
  let formBindHost = $state("127.0.0.1");
  let formBindPort = $state("5432");
  let formRemoteHost = $state("127.0.0.1");
  let formRemotePort = $state("5432");
  let formAutoReconnect = $state(true);
  let formDescription = $state("");
  let formError = $state<string | null>(null);
  let saving = $state(false);

  // Per-row transient state
  let busyTunnelId = $state<string | null>(null);
  let copiedTunnelId = $state<string | null>(null);
  let copyTimer: ReturnType<typeof setTimeout> | null = null;

  // Exposure confirmation alertdialog target
  let exposureConfirmTarget = $state<Tunnel | null>(null);

  const formShowsExposureWarning = $derived(
    formKind === "remote" || isNonLoopbackHost(formBindHost),
  );

  function applyForm(form: ReturnType<typeof emptyTunnelForm>) {
    editingId = form.editingId;
    formName = form.name;
    formConnectionId = form.connectionId;
    formKind = form.kind;
    formBindHost = form.bindHost;
    formBindPort = form.bindPort;
    formRemoteHost = form.remoteHost;
    formRemotePort = form.remotePort;
    formAutoReconnect = form.autoReconnect;
    formDescription = form.description;
    formError = form.error;
    showForm = form.show;
  }

  function openCreateForm() {
    applyForm(emptyTunnelForm(filterConnId ?? connections[0]?.id ?? ""));
  }

  function openEditForm(tunnel: Tunnel) {
    applyForm(tunnelToForm(tunnel));
  }

  function closeForm() {
    showForm = false;
    editingId = null;
    formError = null;
  }

  async function handleSave(e: SubmitEvent) {
    e.preventDefault();
    formError = null;

    const draft = validateTunnelDraft({
      name: formName,
      connectionId: formConnectionId,
      bindHost: formBindHost,
      bindPort: formBindPort,
      kind: formKind,
      remoteHost: formRemoteHost,
      remotePort: formRemotePort,
    });
    if (!draft.ok) {
      formError = draft.error;
      return;
    }
    const { name, bindHost, bindPort, remoteHost, remotePort } = draft;

    saving = true;
    try {
      await saveTunnel({
        id: editingId,
        name,
        connection_id: formConnectionId,
        kind: formKind,
        bind_host: bindHost,
        bind_port: bindPort,
        remote_host: remoteHost,
        remote_port: remotePort,
        auto_reconnect: formAutoReconnect,
        description: formDescription.trim() || null,
      });
      closeForm();
    } catch (err) {
      formError = String(err);
    } finally {
      saving = false;
    }
  }

  async function executeStart(tunnel: Tunnel) {
    busyTunnelId = tunnel.id;
    try {
      await startTunnel(tunnel.id);
      notify(`Started tunnel "${tunnel.name}"`, "success");
    } catch (err) {
      notify(`Failed to start "${tunnel.name}": ${String(err)}`, "error");
    } finally {
      busyTunnelId = null;
    }
  }

  function requestStart(tunnel: Tunnel) {
    if (requiresExposureWarning(tunnel)) {
      exposureConfirmTarget = tunnel;
      return;
    }
    void executeStart(tunnel);
  }

  async function confirmExposureStart() {
    const target = exposureConfirmTarget;
    exposureConfirmTarget = null;
    if (!target) return;
    await executeStart(target);
  }

  async function handleStop(tunnel: Tunnel) {
    busyTunnelId = tunnel.id;
    try {
      await stopTunnel(tunnel.id);
      notify(`Stopped tunnel "${tunnel.name}"`, "info");
    } catch (err) {
      notify(`Failed to stop "${tunnel.name}": ${String(err)}`, "error");
    } finally {
      busyTunnelId = null;
    }
  }

  async function handleDelete(tunnel: Tunnel) {
    busyTunnelId = tunnel.id;
    try {
      await deleteTunnel(tunnel.id);
      if (editingId === tunnel.id) closeForm();
    } catch (err) {
      notify(`Failed to delete "${tunnel.name}": ${String(err)}`, "error");
    } finally {
      busyTunnelId = null;
    }
  }

  function handleCopy(tunnel: Tunnel) {
    copyTunnelEndpoint(tunnel);
    copiedTunnelId = tunnel.id;
    if (copyTimer) clearTimeout(copyTimer);
    copyTimer = setTimeout(() => {
      copiedTunnelId = null;
    }, 1500);
  }

  function exposureBadgeText(tunnel: Tunnel): string {
    const nonLoopback = isNonLoopbackHost(tunnel.bind_host);
    if (tunnel.kind === "remote" && nonLoopback) return "Remote · Exposed";
    if (tunnel.kind === "remote") return "Remote -R";
    return `Exposed ${tunnel.bind_host}`;
  }
</script>

<aside
  class="flex h-full w-[380px] shrink-0 flex-col border-l border-border bg-panel text-primary"
  aria-label="Managed tunnels"
>
  <header class="flex h-[52px] shrink-0 items-center justify-between gap-2 border-b border-border px-4">
    <div class="flex min-w-0 items-center gap-2">
      <ArrowLeftRight size={15} class="shrink-0 text-secondary" aria-hidden="true" />
      <h2 class="type-section truncate">Tunnels</h2>
      <span
        class="count"
        title={`${activeCount} active of ${allTunnels.length} saved tunnels`}
      >
        {String(activeCount).padStart(2, "0")}/{String(allTunnels.length).padStart(2, "0")}
      </span>
    </div>
    <div class="flex items-center gap-1">
      {#if !showForm}
        <button
          type="button"
          class="btn btn-sm btn-primary"
          disabled={connections.length === 0}
          title={connections.length === 0 ? "Add a host connection first" : "Create a new saved tunnel"}
          onclick={openCreateForm}
        >
          <Plus size={13} aria-hidden="true" />
          New tunnel
        </button>
      {/if}
      <button
        type="button"
        class="btn-icon"
        aria-label="Close tunnels drawer"
        title="Close tunnels"
        onclick={closeTunnelsDrawer}
      >
        <X size={14} aria-hidden="true" />
      </button>
    </div>
  </header>

  {#if filteredConnection}
    <div class="flex shrink-0 items-center justify-between gap-2 border-b border-border bg-surface px-4 py-2 text-xs">
      <span class="truncate text-secondary">
        Filtered to <span class="font-mono text-primary">{filteredConnection.name}</span>
      </span>
      <button
        type="button"
        class="btn btn-sm btn-ghost"
        onclick={() => setTunnelsFilterConnectionId(null)}
      >
        Show all
      </button>
    </div>
  {/if}

  <div class="min-h-0 flex-1 overflow-y-auto p-3">
    {#if showForm}
      <form
        class="mb-3 flex flex-col gap-3 rounded-lg border border-border-hover bg-surface p-3"
        onsubmit={handleSave}
      >
        <div class="flex items-center justify-between">
          <h3 class="type-section">{editingId ? "Edit tunnel" : "New tunnel"}</h3>
          <button
            type="button"
            class="btn-icon btn-icon-sm"
            aria-label="Cancel tunnel form"
            onclick={closeForm}
          >
            <X size={13} aria-hidden="true" />
          </button>
        </div>

        <label class="field">
          <span class="field-label">Name</span>
          <input
            type="text"
            class="input"
            placeholder="pg-prod"
            bind:value={formName}
            required
            autocomplete="off"
          />
        </label>

        <div class="grid grid-cols-2 gap-2">
          <label class="field">
            <span class="field-label">Host</span>
            <select class="input" bind:value={formConnectionId} required>
              {#each connections as conn (conn.id)}
                <option value={conn.id}>{conn.name}</option>
              {/each}
            </select>
          </label>

          <label class="field">
            <span class="field-label">Mode</span>
            <select class="input" bind:value={formKind}>
              <option value="local">Local (-L)</option>
              <option value="dynamic">SOCKS5 (-D)</option>
              <option value="remote">Remote (-R)</option>
            </select>
          </label>
        </div>

        <div class="grid grid-cols-3 gap-2">
          <label class="field col-span-2">
            <span class="field-label">
              {formKind === "remote" ? "Remote bind host" : "Bind host"}
            </span>
            <input
              type="text"
              class="input input-mono"
              placeholder="127.0.0.1"
              bind:value={formBindHost}
              required
              autocomplete="off"
            />
          </label>
          <label class="field">
            <span class="field-label">Port</span>
            <input
              type="number"
              min="1"
              max="65535"
              class="input input-mono"
              bind:value={formBindPort}
              required
            />
          </label>
        </div>

        {#if formKind !== "dynamic"}
          <div class="grid grid-cols-3 gap-2">
            <label class="field col-span-2">
              <span class="field-label">
                {formKind === "remote" ? "Local target host" : "Remote target host"}
              </span>
              <input
                type="text"
                class="input input-mono"
                placeholder="127.0.0.1"
                bind:value={formRemoteHost}
                required
                autocomplete="off"
              />
            </label>
            <label class="field">
              <span class="field-label">Target port</span>
              <input
                type="number"
                min="1"
                max="65535"
                class="input input-mono"
                bind:value={formRemotePort}
                required
              />
            </label>
          </div>
        {/if}

        <label class="field">
          <span class="field-label">Description (optional)</span>
          <input
            type="text"
            class="input"
            placeholder="Primary database port forward"
            bind:value={formDescription}
          />
        </label>

        <label class="flex cursor-pointer items-center gap-2 text-xs text-secondary">
          <input type="checkbox" class="checkbox" bind:checked={formAutoReconnect} />
          <span>Auto-reconnect on transient network drops</span>
        </label>

        {#if formShowsExposureWarning}
          <div
            class="flex items-start gap-2 rounded-md border border-warning/40 bg-warning/14 px-2.5 py-2 text-xs text-primary"
            role="note"
          >
            <ShieldAlert size={14} class="mt-0.5 shrink-0 text-warning" aria-hidden="true" />
            <span>
              {#if formKind === "remote" && isNonLoopbackHost(formBindHost)}
                Remote forwarding (<span class="font-mono">-R</span>) with non-loopback bind
                <span class="font-mono">{formBindHost}</span> exposes a local port on the remote network. Confirmation is required before starting.
              {:else if formKind === "remote"}
                Remote forwarding (<span class="font-mono">-R</span>) exposes a local service on the remote host. Confirmation is required before starting.
              {:else}
                Binding to <span class="font-mono">{formBindHost}</span> exposes this tunnel beyond loopback (<span class="font-mono">127.0.0.1</span>). Confirmation is required before starting.
              {/if}
            </span>
          </div>
        {/if}

        {#if formError}
          <p class="field-error" role="alert">{formError}</p>
        {/if}

        <div class="flex items-center justify-end gap-2 pt-1">
          <button type="button" class="btn btn-sm btn-ghost" onclick={closeForm} disabled={saving}>
            Cancel
          </button>
          <button type="submit" class="btn btn-sm btn-primary" disabled={saving}>
            {saving ? "Saving…" : editingId ? "Save changes" : "Save tunnel"}
          </button>
        </div>
      </form>
    {/if}

    {#if leftoverTunnels.length > 0}
      <ul class="mb-3 flex flex-col gap-2" aria-label="Tunnels from another profile">
        {#each leftoverTunnels as tunnel (tunnel.id)}
          {@const runtime = getTunnelState(tunnel.id)}
          {@const busy = busyTunnelId === tunnel.id || runtime.state === "starting"}
          {@const endpoint = tunnelEndpoint(tunnel)}
          {@const openedEnv = tunnelOpenedIn(tunnel.id)}
          <li
            class="flex flex-col gap-2 rounded-lg border border-border bg-surface p-3"
            data-tunnel-id={tunnel.id}
          >
            <div class="flex items-start justify-between gap-2">
              <div class="flex min-w-0 items-center gap-2">
                <span class={lampClass(runtime)} title={statusText(runtime)}></span>
                <span class="sr-only">{statusText(runtime)}</span>
                <div class="min-w-0">
                  <div class="flex flex-wrap items-center gap-1.5">
                    <span class="truncate text-sm font-medium text-primary">{tunnel.name}</span>
                    <span class="tag">{kindBadgeLabel(tunnel.kind)}</span>
                    {#if openedEnv}
                      <span class="badge badge-neutral" title={`Opened in profile ${openedEnv}`}>{openedEnv}</span>
                    {:else}
                      <span class="badge badge-neutral" title="Opened in another profile">Other profile</span>
                    {/if}
                  </div>
                  <div class="type-meta truncate">
                    Still running from another profile. Stop it here, or switch back to manage it.
                  </div>
                </div>
              </div>
              <div class="flex shrink-0 items-center gap-1">
                <button
                  type="button"
                  class="btn btn-sm btn-secondary"
                  disabled={busy}
                  onclick={() => void handleStop(tunnel)}
                  aria-label={`Stop tunnel ${tunnel.name}`}
                >
                  <Square size={11} aria-hidden="true" />
                  Stop
                </button>
              </div>
            </div>
            <div class="flex items-center justify-between gap-2 rounded-md border border-border bg-panel px-2 py-1.5">
              <span class="min-w-0 truncate font-mono text-xs text-secondary" title={tunnelRouteSummary(tunnel)}>
                {tunnelRouteSummary(tunnel)}
              </span>
              <span class="font-mono text-xs text-muted">{endpoint}</span>
            </div>
          </li>
        {/each}
      </ul>
    {/if}

    {#if loading && visibleTunnels.length === 0 && leftoverTunnels.length === 0}
      <div class="flex items-center justify-center py-10 text-xs text-muted">
        Loading tunnels…
      </div>
    {:else if visibleTunnels.length === 0 && leftoverTunnels.length === 0}
      <div class="empty-state py-10">
        <div class="empty-state-icon">
          <ArrowLeftRight size={18} aria-hidden="true" />
        </div>
        <div class="empty-state-title">
          {filteredConnection ? `No tunnels for ${filteredConnection.name}` : "No saved tunnels"}
        </div>
        <p class="empty-state-desc">
          Save local forwards (<span class="font-mono">-L</span>), remote forwards (<span class="font-mono">-R</span>), or SOCKS5 proxies (<span class="font-mono">-D</span>) to start and stop them from the Console.
        </p>
        {#if !showForm && connections.length > 0}
          <div class="empty-state-action">
            <button type="button" class="btn btn-sm btn-primary" onclick={openCreateForm}>
              <Plus size={13} aria-hidden="true" />
              New tunnel
            </button>
          </div>
        {/if}
      </div>
    {:else}
      <ul class="flex flex-col gap-2" aria-label="Saved tunnels">
        {#each visibleTunnels as tunnel (tunnel.id)}
          {@const runtime = getTunnelState(tunnel.id)}
          {@const live = isTunnelLive(runtime)}
          {@const busy = busyTunnelId === tunnel.id || runtime.state === "starting"}
          {@const host = connectionById.get(tunnel.connection_id)}
          {@const exposed = requiresExposureWarning(tunnel)}
          {@const endpoint = tunnelEndpoint(tunnel)}
          <li
            class="flex flex-col gap-2 rounded-lg border border-border bg-surface p-3"
            data-tunnel-id={tunnel.id}
          >
            <div class="flex items-start justify-between gap-2">
              <div class="flex min-w-0 items-center gap-2">
                <span
                  class={lampClass(runtime)}
                  title={statusText(runtime)}
                ></span>
                <span class="sr-only">{statusText(runtime)}</span>
                <div class="min-w-0">
                  <div class="flex flex-wrap items-center gap-1.5">
                    <span class="truncate text-sm font-medium text-primary">{tunnel.name}</span>
                    <span class="tag">{kindBadgeLabel(tunnel.kind)}</span>
                    {#if exposed}
                      <span
                        class="badge badge-warning"
                        title="Requires confirmation before starting due to network exposure"
                      >
                        <ShieldAlert size={11} aria-hidden="true" />
                        {exposureBadgeText(tunnel)}
                      </span>
                    {/if}
                  </div>
                  <div class="type-meta truncate">
                    {host ? host.name : "Unknown host"}
                    {#if tunnel.description}
                      · {tunnel.description}
                    {/if}
                  </div>
                </div>
              </div>

              <div class="flex shrink-0 items-center gap-1">
                {#if live}
                  <button
                    type="button"
                    class="btn btn-sm btn-secondary"
                    disabled={busy}
                    onclick={() => void handleStop(tunnel)}
                    aria-label={`Stop tunnel ${tunnel.name}`}
                  >
                    <Square size={11} aria-hidden="true" />
                    Stop
                  </button>
                {:else}
                  <button
                    type="button"
                    class="btn btn-sm btn-primary"
                    disabled={busy}
                    onclick={() => requestStart(tunnel)}
                    aria-label={`Start tunnel ${tunnel.name}`}
                  >
                    <Play size={11} aria-hidden="true" />
                    Start
                  </button>
                {/if}
              </div>
            </div>

            <div class="flex items-center justify-between gap-2 rounded-md border border-border bg-panel px-2 py-1.5">
              <span
                class="min-w-0 truncate font-mono text-xs text-secondary"
                title={tunnelRouteSummary(tunnel)}
              >
                {tunnelRouteSummary(tunnel)}
              </span>
              <div class="flex shrink-0 items-center gap-0.5">
                <button
                  type="button"
                  class="btn-icon btn-icon-sm"
                  aria-label={`Copy endpoint ${endpoint}`}
                  title={`Copy ${endpoint}`}
                  onclick={() => handleCopy(tunnel)}
                >
                  {#if copiedTunnelId === tunnel.id}
                    <Check size={13} class="text-success" aria-hidden="true" />
                  {:else}
                    <Copy size={13} aria-hidden="true" />
                  {/if}
                </button>
                <button
                  type="button"
                  class="btn-icon btn-icon-sm"
                  aria-label={`Edit tunnel ${tunnel.name}`}
                  title="Edit tunnel"
                  disabled={live || busy}
                  onclick={() => openEditForm(tunnel)}
                >
                  <Pencil size={13} aria-hidden="true" />
                </button>
                <button
                  type="button"
                  class="btn-icon btn-icon-sm btn-icon-danger"
                  aria-label={`Delete tunnel ${tunnel.name}`}
                  title="Delete tunnel"
                  disabled={busy}
                  onclick={() => void handleDelete(tunnel)}
                >
                  <Trash2 size={13} aria-hidden="true" />
                </button>
              </div>
            </div>

            {#if runtime.state === "active"}
              <div class="flex items-center justify-between text-xs text-secondary">
                <span class="badge badge-accent">Active</span>
                <span class="font-mono text-xs text-muted">{endpoint}</span>
              </div>
            {:else if runtime.state === "reconnecting"}
              <div class="flex items-center gap-1.5 text-xs text-warning" role="status">
                <span>
                  Reconnecting (attempt {runtime.attempt}, retry in {Math.max(1, Math.round(runtime.next_retry_ms / 1000))}s): {runtime.last_error}
                </span>
              </div>
            {:else if runtime.state === "failed"}
              <div class="rounded-md bg-error/14 px-2 py-1 text-xs text-error" role="alert">
                {runtime.reason}
              </div>
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
  </div>
</aside>

<ModalShell
  open={exposureConfirmTarget !== null}
  title="Confirm network-exposed tunnel"
  role="alertdialog"
  width="sm"
  onClose={() => (exposureConfirmTarget = null)}
>
  {#if exposureConfirmTarget}
    {@const target = exposureConfirmTarget}
    {@const targetNonLoopback = isNonLoopbackHost(target.bind_host)}
    <div class="modal-header">
      <div class="flex items-center gap-2">
        <ShieldAlert size={16} class="shrink-0 text-warning" aria-hidden="true" />
        <h2 class="modal-title">Confirm exposed tunnel</h2>
      </div>
      <button
        type="button"
        class="btn-icon modal-close"
        aria-label="Close confirmation dialog"
        onclick={() => (exposureConfirmTarget = null)}
      >
        <X size={14} aria-hidden="true" />
      </button>
    </div>

    <div class="modal-body flex flex-col gap-3 text-sm text-secondary">
      <p>
        Starting <strong class="text-primary">{target.name}</strong> opens a network-exposed port forward:
      </p>
      <div class="rounded-md border border-border bg-panel px-3 py-2 font-mono text-xs text-primary">
        {kindBadgeLabel(target.kind)} · {tunnelRouteSummary(target)}
      </div>
      <ul class="flex flex-col gap-1.5 text-xs text-secondary">
        {#if target.kind === "remote"}
          <li>
            Remote forwarding (<span class="font-mono">-R</span>) exposes a local service on the remote host.
          </li>
        {/if}
        {#if targetNonLoopback}
          <li>
            Binding to <span class="font-mono">{target.bind_host}</span> listens beyond loopback (<span class="font-mono">127.0.0.1</span>) and may accept connections from other hosts on the network.
          </li>
        {/if}
      </ul>
    </div>

    <div class="modal-footer">
      <button
        type="button"
        class="btn btn-secondary"
        data-autofocus
        onclick={() => (exposureConfirmTarget = null)}
      >
        Cancel
      </button>
      <button
        type="button"
        class="btn btn-danger"
        onclick={() => void confirmExposureStart()}
      >
        Start exposed tunnel
      </button>
    </div>
  {/if}
</ModalShell>
