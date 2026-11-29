<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { untrack } from "svelte";
  import { SvelteSet } from "svelte/reactivity";
  import { Maximize2, Minimize2, X } from "lucide-svelte";
  import type {
    Connection,
    UploadEventPayload,
    UploadFinishedPayload,
  } from "$lib/types";
  import { notify } from "$lib/stores/notifications.svelte";
  import { appState } from "$lib/stores/appState.svelte";
  import ModalShell from "$lib/components/ui/ModalShell.svelte";
  import UploadHostPicker from "./upload/UploadHostPicker.svelte";
  import UploadSourceForm from "./upload/UploadSourceForm.svelte";
  import UploadProgressPanel from "./upload/UploadProgressPanel.svelte";
  import {
    computeGroups,
    computeHostSummary,
    computeOverallProgress,
    createUploadRow,
    fromHostUploadResult,
    rowKey,
    type UploadRow,
  } from "./upload/uploadTypes";

  interface Props {
    show: boolean;
    connections: Connection[];
    initialConnectionIds?: string[];
    initialRemoteDir?: string | null;
    onClose: () => void;
    onComplete?: (touchedConnectionIds: string[]) => void;
  }

  let {
    show,
    connections,
    initialConnectionIds = undefined,
    initialRemoteDir = null,
    onClose,
    onComplete,
  }: Props = $props();

  // ─── Modal state ─────────────────────────────────────────────────────────────
  let isFullscreen = $state(false);
  let initialized = $state(false);

  // ─── Sources ─────────────────────────────────────────────────────────────────
  let sources = $state.raw<string[]>([]);
  let dragging = $state(false);

  // ─── Targets ─────────────────────────────────────────────────────────────────
  const MAX_VISIBLE_TAGS = 5;
  const selectedIds = new SvelteSet<string>();
  let hostFilter = $state("");
  let tagFilter = $state<string | null>(null);
  let showAllTags = $state(false);
  let remoteDir = $state("/");

  // ─── Run state ───────────────────────────────────────────────────────────────
  let rows = $state<Record<string, UploadRow>>({});
  let jobPaths = $state.raw<string[]>([]);
  let jobConnectionIds = $state.raw<string[]>([]);
  let running = $state(false);
  let cancelling = $state(false);
  let hasRun = $state(false);
  let jobError = $state<string | null>(null);
  let activeJobId: string | null = null;
  let awaitingJob = false;
  let pendingEvents: UploadEventPayload[] = [];
  let pendingFinished: UploadFinishedPayload | null = null;

  let unlistenEvent: UnlistenFn | null = null;
  let unlistenFinished: UnlistenFn | null = null;

  $effect(() => {
    if (show && !initialized) {
      untrack(() => {
        sources = [];
        rows = {};
        jobPaths = [];
        jobConnectionIds = [];
        activeJobId = null;
        awaitingJob = false;
        pendingEvents = [];
        pendingFinished = null;
        hasRun = false;
        running = false;
        cancelling = false;
        jobError = null;
        remoteDir = initialRemoteDir || appState.settings.sftp_default_remote_path || "/";
        // Never preselect hosts implicitly: uploading overwrites remote files.
        replaceSelection(initialConnectionIds ?? []);
      });
      initialized = true;
    } else if (!show) {
      initialized = false;
      showAllTags = false;
    }
  });

  // Subscriptions live as long as the modal is open: the backend can emit the
  // first `Started` event before `start_upload` resolves with the job id.
  $effect(() => {
    if (!show) return;
    let disposed = false;

    listen<UploadEventPayload>("upload-event", (e) => handleUploadEvent(e.payload))
      .then((un) => {
        if (disposed) un();
        else unlistenEvent = un;
      })
      .catch((err) => {
        console.error("Failed to listen for upload-event:", err);
      });
    listen<UploadFinishedPayload>("upload-finished", (e) => handleUploadFinished(e.payload))
      .then((un) => {
        if (disposed) un();
        else unlistenFinished = un;
      })
      .catch((err) => {
        console.error("Failed to listen for upload-finished:", err);
      });

    // Drag & drop of OS files is delivered by the Tauri webview, not the DOM.
    let unlistenDrop: UnlistenFn | null = null;
    try {
      getCurrentWebview()
        .onDragDropEvent((event) => {
          if (event.payload.type === "over" || event.payload.type === "enter") {
            dragging = true;
          } else if (event.payload.type === "drop") {
            dragging = false;
            if (!running) addSources(event.payload.paths);
          } else {
            dragging = false;
          }
        })
        .then((un) => {
          if (disposed) un();
          else unlistenDrop = un;
        })
        .catch(() => {});
    } catch {
      // No Tauri webview (browser/e2e mock): the pickers still work.
    }

    return () => {
      disposed = true;
      unlistenEvent?.();
      unlistenFinished?.();
      unlistenDrop?.();
      unlistenEvent = null;
      unlistenFinished = null;
    };
  });

  const prodIds = $derived(
    new Set(
      connections
        .filter(
          (c) =>
            c.name.toLowerCase().includes("prod") ||
            c.tags.some((t) => t.toLowerCase().includes("prod")),
        )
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

  const rowList = $derived(Object.values(rows));
  const failedRows = $derived(rowList.filter((r) => r.status === "failed"));
  const hostSummary = $derived(computeHostSummary(rowList));
  const groups = $derived(computeGroups(rowList, jobPaths, jobConnectionIds));
  const overall = $derived(computeOverallProgress(rowList));

  // ─── Selection helpers ───────────────────────────────────────────────────────
  function toggleSelect(id: string) {
    if (selectedIds.has(id)) selectedIds.delete(id);
    else selectedIds.add(id);
  }

  function replaceSelection(ids: Iterable<string>) {
    selectedIds.clear();
    for (const id of ids) selectedIds.add(id);
  }

  function selectAll() {
    for (const c of isFiltered ? filteredConnections : connections) selectedIds.add(c.id);
  }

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

  // ─── Sources ─────────────────────────────────────────────────────────────────
  function addSources(paths: string[]) {
    if (paths.length === 0) return;
    const seen = new Set(sources);
    const next = [...sources];
    for (const p of paths) {
      if (p && !seen.has(p)) {
        seen.add(p);
        next.push(p);
      }
    }
    if (next.length !== sources.length) sources = next;
  }

  function removeSource(path: string) {
    sources = sources.filter((p) => p !== path);
  }

  async function pickFiles() {
    try {
      const picked = await invoke<string[]>("pick_upload_files");
      addSources(picked ?? []);
    } catch (err) {
      notify(`File picker failed: ${err}`, "error");
    }
  }

  async function pickFolder() {
    try {
      const picked = await invoke<string | null>("pick_upload_folder");
      if (picked) addSources([picked]);
    } catch (err) {
      notify(`Folder picker failed: ${err}`, "error");
    }
  }

  function onDomDrop(e: DragEvent) {
    e.preventDefault();
    dragging = false;
  }

  // ─── Run ─────────────────────────────────────────────────────────────────────
  function upsert(localPath: string, connectionId: string, update: (row: UploadRow) => UploadRow) {
    const key = rowKey(localPath, connectionId);
    const base = rows[key] ?? createUploadRow(connections, localPath, connectionId);
    rows = { ...rows, [key]: update(base) };
  }

  function applyEvent(payload: UploadEventPayload) {
    const { localPath, event } = payload;
    if (event.kind === "started") {
      upsert(localPath, event.connectionId, (row) => ({
        ...row,
        name: event.name,
        host: event.host,
        status: "uploading",
        startedAt: row.startedAt ?? Date.now(),
      }));
    } else if (event.kind === "progress") {
      upsert(localPath, event.connectionId, (row) => {
        const elapsed = row.startedAt ? (Date.now() - row.startedAt) / 1000 : 0;
        return {
          ...row,
          status: "uploading",
          bytesDone: event.bytesDone,
          bytesTotal: event.bytesTotal ?? row.bytesTotal,
          speed: elapsed > 0.2 ? event.bytesDone / elapsed : row.speed,
        };
      });
    } else {
      const result = event.result;
      upsert(localPath, result.connectionId, (row) => ({ ...row, ...fromHostUploadResult(result) }));
    }
  }

  function handleUploadEvent(payload: UploadEventPayload) {
    if (payload.jobId !== activeJobId) {
      // Events for a job whose id we have not received yet: buffer them.
      if (awaitingJob) pendingEvents.push(payload);
      return;
    }
    applyEvent(payload);
  }

  function handleUploadFinished(payload: UploadFinishedPayload) {
    if (payload.jobId !== activeJobId) {
      // The job can finish before `start_upload` resolves with its id.
      if (awaitingJob) pendingFinished = payload;
      return;
    }

    const next = { ...rows };
    if (payload.cancelled) {
      for (const [key, row] of Object.entries(next)) {
        if (row.status === "queued" || row.status === "uploading") {
          next[key] = { ...row, status: "cancelled" };
        }
      }
    } else {
      for (const entry of payload.results ?? []) {
        for (const host of entry.hosts) {
          const key = rowKey(entry.localPath, host.connectionId);
          const base = next[key] ?? createUploadRow(connections, entry.localPath, host.connectionId);
          next[key] = { ...base, ...fromHostUploadResult(host) };
        }
      }
    }
    rows = next;
    running = false;
    cancelling = false;
    hasRun = true;
    activeJobId = null;
    awaitingJob = false;
    pendingEvents = [];
    jobError = payload.error ?? null;

    if (payload.error) {
      notify(`Upload failed: ${payload.error}`, "error");
    } else if (payload.cancelled) {
      notify("Upload cancelled", "info");
    } else {
      const { done, failed } = hostSummary;
      notify(
        failed > 0
          ? `Upload finished: ${done} host${done === 1 ? "" : "s"} succeeded, ${failed} failed`
          : `Upload finished: ${done} host${done === 1 ? "" : "s"} updated`,
        failed > 0 ? "error" : "success",
      );
    }

    const touched = Array.from(
      new Set(Object.values(rows).filter((r) => r.status === "done").map((r) => r.connectionId)),
    );
    onComplete?.(touched);
  }

  async function runUpload(paths: string[], connectionIds: string[], seed = true) {
    running = true;
    cancelling = false;
    jobError = null;
    awaitingJob = true;
    pendingEvents = [];
    pendingFinished = null;
    jobPaths = paths;
    jobConnectionIds = connectionIds;

    if (seed) {
      const next = { ...rows };
      for (const path of paths) {
        for (const id of connectionIds) {
          next[rowKey(path, id)] = createUploadRow(connections, path, id);
        }
      }
      rows = next;
    }

    try {
      const jobId = await invoke<string>("start_upload", {
        connectionIds,
        localPaths: paths,
        remoteDir: remoteDir.trim(),
        parallel: null,
      });
      activeJobId = jobId;
      awaitingJob = false;
      const buffered = pendingEvents;
      pendingEvents = [];
      for (const payload of buffered) applyEvent(payload);
      const bufferedFinished = pendingFinished;
      pendingFinished = null;
      if (bufferedFinished) handleUploadFinished(bufferedFinished);
    } catch (err) {
      awaitingJob = false;
      pendingEvents = [];
      pendingFinished = null;
      running = false;
      jobError = String(err);
      notify(`Upload failed to start: ${err}`, "error");
    }
  }

  async function startUpload() {
    if (sources.length === 0) {
      notify("Add at least one file or folder.", "error");
      return;
    }
    if (selectedIds.size === 0) {
      notify("Select at least one host.", "error");
      return;
    }
    if (!remoteDir.trim()) {
      notify("Enter a destination directory.", "error");
      return;
    }
    await runUpload([...sources], targetedConnections.map((c) => c.id));
  }

  function retryFailed() {
    const failed = Object.values(rows).filter((r) => r.status === "failed");
    if (failed.length === 0) return;
    const paths = Array.from(new Set(failed.map((r) => r.localPath)));
    const connectionIds = Array.from(new Set(failed.map((r) => r.connectionId)));
    const next = { ...rows };
    for (const row of failed) {
      next[rowKey(row.localPath, row.connectionId)] = {
        ...row,
        status: "queued",
        bytesDone: 0,
        speed: 0,
        startedAt: null,
        error: null,
      };
    }
    rows = next;
    void runUpload(paths, connectionIds, false);
  }

  async function cancelUpload() {
    if (!activeJobId || cancelling) return;
    cancelling = true;
    try {
      await invoke("cancel_upload", { jobId: activeJobId });
    } catch (err) {
      cancelling = false;
      notify(`Failed to cancel: ${err}`, "error");
    }
  }

  function resetResults() {
    rows = {};
    jobPaths = [];
    jobConnectionIds = [];
    hasRun = false;
    jobError = null;
  }
</script>

<svelte:window
  onkeydown={(e) => {
    if (!show) return;
    if ((e.ctrlKey || e.metaKey) && e.key === "Enter" && !running) {
      e.preventDefault();
      void startUpload();
    }
  }}
/>

{#if show}
  <ModalShell
    open={show}
    title="Upload files to hosts"
    {onClose}
    closeOnEscape={!running}
    closeOnBackdrop={!running}
    width={isFullscreen ? "full" : "lg"}
    panelStyle={isFullscreen ? "" : "max-width: 1120px; height: min(780px, calc(100dvh - 48px));"}
    overlayStyle={isFullscreen ? "padding: 0" : ""}
  >
    <header class="modal-header">
      <div class="min-w-0">
        <h2 class="modal-title">Upload files to hosts</h2>
        <p class="modal-subtitle">
          Copy files or folders to several servers at once, in parallel.
        </p>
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
        <button
          type="button"
          class="modal-close mr-0 mt-0"
          aria-label="Close"
          title={running ? "Cancel the active upload before closing" : "Close"}
          disabled={running}
          onclick={onClose}
        >
          <X size={16} />
        </button>
      </div>
    </header>

    <div class="flex min-h-0 flex-1 overflow-hidden">
      <UploadHostPicker
        totalConnections={connections.length}
        selectedCount={selectedIds.size}
        {filteredConnections}
        {selectedIds}
        {prodIds}
        {allTags}
        {visibleTags}
        {hiddenTagCount}
        maxVisibleTags={MAX_VISIBLE_TAGS}
        {running}
        bind:hostFilter
        bind:tagFilter
        bind:showAllTags
        onToggleSelect={toggleSelect}
        onSelectAll={selectAll}
        onSelectNone={selectNone}
        onSelectInvert={selectInvert}
        onSelectProdOnly={() => replaceSelection(prodIds)}
        onSelectNonProd={() => replaceSelection(connections.filter((c) => !prodIds.has(c.id)).map((c) => c.id))}
      />

      <!-- Sources, destination and progress -->
      <section class="flex min-w-0 flex-1 flex-col">
        <UploadSourceForm
          {sources}
          bind:dragging
          bind:remoteDir
          {running}
          {hasRun}
          {hasProductionTarget}
          selectedCount={selectedIds.size}
          {onDomDrop}
          onRemoveSource={removeSource}
          onPickFiles={pickFiles}
          onPickFolder={pickFolder}
          onResetResults={resetResults}
          onStartUpload={startUpload}
        />

        <UploadProgressPanel
          {jobError}
          {running}
          {hasRun}
          {cancelling}
          failedCount={failedRows.length}
          {hostSummary}
          {overall}
          {groups}
          onCancelUpload={cancelUpload}
          onRetryFailed={retryFailed}
        />
      </section>
    </div>
  </ModalShell>
{/if}
