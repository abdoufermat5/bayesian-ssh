<script module lang="ts">
  export type { RemoteFileEntry } from "./sftp/sftpUtils";
</script>

<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import type { Connection, UploadFinishedPayload } from "$lib/types";
  import CustomSelect from "$lib/components/ui/CustomSelect.svelte";
  import { appState } from "$lib/stores/appState.svelte";
  import { notify } from "$lib/stores/notifications.svelte";
  import { pendingFilesRequest, takeFilesRequest } from "$lib/stores/filesHost.svelte";
  import { formatBytes } from "$lib/utils/format";
  import { copyTextWithFallback } from "$lib/utils/clipboard";
  import {
    buildBreadcrumbs,
    joinRemotePath,
    parentOf,
    siblingPath,
    validateEntryName,
    type RemoteFileEntry,
  } from "./sftp/sftpUtils";
  import SftpToolbar from "./sftp/SftpToolbar.svelte";
  import SftpFileList from "./sftp/SftpFileList.svelte";
  import SftpModals from "./sftp/SftpModals.svelte";

  interface Props {
    connections: Connection[];
    /** Open the upload modal with this connection and directory preselected. */
    onOpenUpload: (connectionId: string | null, remoteDir: string) => void;
  }

  let { connections, onOpenUpload }: Props = $props();

  let selectedConnectionId = $state<string | null>(null);
  let currentPath = $state<string>(appState.settings.sftp_default_remote_path || "/");
  let pathInput = $state<string>("");
  let editingPath = $state(false);
  let filterQuery = $state<string>("");
  let debouncedFilterQuery = $state<string>("");
  let viewMode = $state<"list" | "grid">("list");

  const FILTER_DEBOUNCE_MS = 120;
  $effect(() => {
    const raw = filterQuery;
    if (!raw.trim()) {
      debouncedFilterQuery = "";
      return;
    }
    const timer = setTimeout(() => {
      debouncedFilterQuery = raw;
    }, FILTER_DEBOUNCE_MS);
    return () => clearTimeout(timer);
  });

  let showHidden = $state<boolean>(appState.settings.sftp_show_hidden_files !== false);
  let entries = $state.raw<RemoteFileEntry[]>([]);
  let selectedPath = $state<string | null>(null);
  let isConnected = $state<boolean>(false);
  let loading = $state<boolean>(false);
  let errorMsg = $state<string | null>(null);
  let copiedPath = $state<string | null>(null);
  let downloadingPaths = $state<Record<string, boolean>>({});

  // New folder modal
  let showNewFolderModal = $state(false);
  let newFolderName = $state("");
  let newFolderError = $state<string | null>(null);
  let creatingFolder = $state(false);

  // Rename modal
  let renameTarget = $state<RemoteFileEntry | null>(null);
  let renameValue = $state("");
  let renameError = $state<string | null>(null);
  let renaming = $state(false);

  // Delete confirmation modal
  let deleteTarget = $state<RemoteFileEntry | null>(null);
  let deleting = $state(false);

  // Bumped per listing request (and on host switch / disconnect) so a slow
  // response for an older path or another host never overwrites newer state.
  let loadSeq = 0;

  const selectedConnection = $derived.by(() => {
    if (selectedConnectionId) {
      return connections.find((c) => c.id === selectedConnectionId) ?? connections[0] ?? null;
    }
    return connections.length > 0 ? connections[0] : null;
  });

  // "Browse files" on a host (Hosts list, palette, or terminal OSC 7 jump) preselects it and connects immediately.
  $effect(() => {
    const req = pendingFilesRequest();
    if (!req) return;
    const conn = connections.find((c) => c.id === req.connectionId);
    if (!conn) {
      if (connections.length > 0) takeFilesRequest();
      return;
    }
    takeFilesRequest();
    selectedConnectionId = conn.id;
    selectedPath = null;
    entries = [];
    const targetPath = req.initialPath ?? currentPath;
    currentPath = targetPath;
    loadDirectory(targetPath, conn);
  });

  const hostOptions = $derived(
    connections.map((c) => ({ value: c.id, label: `${c.name} (${c.user}@${c.host})` })),
  );

  const pathBreadcrumbs = $derived(buildBreadcrumbs(currentPath));
  const canGoUp = $derived(parentOf(currentPath) !== null);

  const hiddenCount = $derived(entries.reduce((n, e) => n + (e.name.startsWith(".") ? 1 : 0), 0));
  const visibleEntries = $derived(
    showHidden || hiddenCount === 0 ? entries : entries.filter((e) => !e.name.startsWith(".")),
  );

  const indexedVisibleEntries = $derived(
    visibleEntries.map((entry) => ({
      entry,
      nameLower: entry.name.toLowerCase(),
      permsLower: entry.permissions.toLowerCase(),
    })),
  );

  const filteredEntries = $derived.by(() => {
    const query = debouncedFilterQuery.trim().toLowerCase();
    if (!query) return visibleEntries;
    const out: RemoteFileEntry[] = [];
    for (const item of indexedVisibleEntries) {
      if (item.nameLower.includes(query) || item.permsLower.includes(query)) {
        out.push(item.entry);
      }
    }
    return out;
  });

  const summary = $derived.by(() => {
    let dirs = 0;
    let files = 0;
    let totalSize = 0;
    for (const e of visibleEntries) {
      if (e.is_dir) dirs += 1;
      else {
        files += 1;
        totalSize += e.size;
      }
    }
    return { dirs, files, totalSize };
  });

  async function loadDirectory(path: string, connectionOverride?: Connection | null) {
    const conn = connectionOverride ?? selectedConnection;
    if (!conn) return;
    const seq = ++loadSeq;
    loading = true;
    errorMsg = null;
    editingPath = false;
    try {
      const res = await invoke<RemoteFileEntry[]>("list_remote_directory", {
        connectionName: conn.name,
        remotePath: path,
      });
      if (seq !== loadSeq) return;
      entries = res;
      currentPath = path;
      selectedPath = null;
      isConnected = true;
    } catch (err: unknown) {
      if (seq !== loadSeq) return;
      errorMsg = String(err);
      notify(`SFTP error: ${err}`, "error");
    } finally {
      if (seq === loadSeq) loading = false;
    }
  }

  function resetSession() {
    loadSeq += 1;
    loading = false;
    isConnected = false;
    editingPath = false;
    selectedPath = null;
    entries = [];
  }

  // Refresh the listing when an upload lands on the host this view shows.
  $effect(() => {
    let disposed = false;
    let unlisten: UnlistenFn | null = null;

    listen<UploadFinishedPayload>("upload-finished", (event) => {
      if (disposed || !isConnected) return;
      const connectionId = selectedConnection?.id;
      const touched = (event.payload.results ?? []).some((entry) =>
        entry.hosts.some((host) => host.connectionId === connectionId && host.ok),
      );
      if (touched) loadDirectory(currentPath);
    })
      .then((un) => {
        if (disposed) un();
        else unlisten = un;
      })
      .catch(() => {});

    return () => {
      disposed = true;
      unlisten?.();
    };
  });

  function handleConnectClick() {
    if (isConnected) {
      resetSession();
      errorMsg = null;
      notify("Disconnected from SFTP session", "info");
    } else {
      loadDirectory(currentPath);
    }
  }

  function startEditingPath() {
    pathInput = currentPath;
    editingPath = true;
  }

  function goToPath() {
    const nextPath = pathInput.trim() || "/";
    loadDirectory(nextPath);
  }

  function navigateUp() {
    const parent = parentOf(currentPath);
    if (parent !== null) loadDirectory(parent);
  }

  function handleEntryClick(entry: RemoteFileEntry, e?: MouseEvent) {
    e?.stopPropagation();
    if (entry.is_dir) {
      loadDirectory(entry.path);
    } else {
      selectedPath = entry.path;
    }
  }

  function copyPath(p: string) {
    copyTextWithFallback(p);
    copiedPath = p;
    notify(`Copied remote path: ${p}`, "success");
    setTimeout(() => {
      if (copiedPath === p) copiedPath = null;
    }, 2000);
  }

  async function handleDownload(entry: RemoteFileEntry) {
    if (!selectedConnection || entry.is_dir || downloadingPaths[entry.path]) return;
    try {
      const localPath = await invoke<string | null>("save_remote_file", {
        defaultName: entry.name,
      });
      if (!localPath) return;
      downloadingPaths = { ...downloadingPaths, [entry.path]: true };
      await invoke<number>("download_remote_file", {
        connectionName: selectedConnection.name,
        remotePath: entry.path,
        localPath,
      });
      notify(`Downloaded ${entry.name}`, "success");
    } catch (err) {
      notify(`Download failed: ${err}`, "error");
    } finally {
      const next = { ...downloadingPaths };
      delete next[entry.path];
      downloadingPaths = next;
    }
  }

  function openNewFolderModal() {
    newFolderName = "";
    newFolderError = null;
    showNewFolderModal = true;
  }

  async function handleCreateFolder(e?: SubmitEvent) {
    e?.preventDefault();
    if (!selectedConnection || creatingFolder) return;
    const err = validateEntryName(newFolderName);
    if (err) {
      newFolderError = err;
      return;
    }
    const name = newFolderName.trim();
    creatingFolder = true;
    newFolderError = null;
    try {
      await invoke("create_remote_directory", {
        connectionName: selectedConnection.name,
        remotePath: joinRemotePath(currentPath, name),
      });
      showNewFolderModal = false;
      notify(`Created folder ${name}`, "success");
      await loadDirectory(currentPath);
    } catch (err) {
      newFolderError = String(err);
      notify(`Failed to create folder: ${err}`, "error");
    } finally {
      creatingFolder = false;
    }
  }

  function openRenameModal(entry: RemoteFileEntry) {
    renameTarget = entry;
    renameValue = entry.name;
    renameError = null;
  }

  async function handleRename(e?: SubmitEvent) {
    e?.preventDefault();
    if (!selectedConnection || !renameTarget || renaming) return;
    const err = validateEntryName(renameValue);
    if (err) {
      renameError = err;
      return;
    }
    const newName = renameValue.trim();
    if (newName === renameTarget.name) {
      renameTarget = null;
      return;
    }
    renaming = true;
    renameError = null;
    try {
      await invoke("rename_remote_entry", {
        connectionName: selectedConnection.name,
        fromPath: renameTarget.path,
        toPath: siblingPath(renameTarget.path, currentPath, newName),
      });
      renameTarget = null;
      notify(`Renamed to ${newName}`, "success");
      await loadDirectory(currentPath);
    } catch (err) {
      renameError = String(err);
      notify(`Rename failed: ${err}`, "error");
    } finally {
      renaming = false;
    }
  }

  function openDeleteModal(entry: RemoteFileEntry) {
    deleteTarget = entry;
  }

  async function handleDelete() {
    if (!selectedConnection || !deleteTarget || deleting) return;
    const target = deleteTarget;
    deleting = true;
    try {
      await invoke("delete_remote_entry", {
        connectionName: selectedConnection.name,
        remotePath: target.path,
        isDir: target.is_dir,
      });
      if (selectedPath === target.path) selectedPath = null;
      deleteTarget = null;
      notify(`Deleted ${target.name}`, "success");
      await loadDirectory(currentPath);
    } catch (err) {
      notify(`Delete failed: ${err}`, "error");
    } finally {
      deleting = false;
    }
  }
</script>

<div class="view select-none">
  <header class="view-header">
    <div class="flex min-w-0 items-baseline gap-2.5">
      <h1 class="view-title">Files</h1>
      {#if isConnected && selectedConnection}
        <span class="flex min-w-0 items-center gap-1.5 text-sm text-muted">
          <span class="status-dot status-dot-sm status-dot-success self-center" aria-hidden="true"></span>
          <span class="truncate font-mono text-xs">{selectedConnection.user}@{selectedConnection.host}</span>
        </span>
      {:else}
        <span class="text-sm text-muted">Not connected</span>
      {/if}
    </div>
    <div class="view-actions">
      <div class="w-72">
        <CustomSelect
          label="Host"
          options={hostOptions}
          value={selectedConnection?.id ?? ""}
          placeholder="No hosts"
          disabled={connections.length === 0}
          onChange={(val) => {
            const wasConnected = isConnected;
            selectedConnectionId = val;
            selectedPath = null;
            errorMsg = null;
            const nextConn = connections.find((c) => c.id === val) ?? null;
            if (wasConnected && nextConn) {
              entries = [];
              loadDirectory(currentPath, nextConn);
            } else {
              resetSession();
            }
          }}
        />
      </div>
      {#if isConnected}
        <button type="button" class="btn btn-secondary" onclick={handleConnectClick}>
          Disconnect
        </button>
      {:else}
        <button
          type="button"
          class="btn btn-primary"
          onclick={handleConnectClick}
          disabled={!selectedConnection || loading}
        >
          {#if loading}
            <span class="spinner size-3"></span>
            Connecting
          {:else}
            Connect
          {/if}
        </button>
      {/if}
    </div>
  </header>

  {#if isConnected}
    <SftpToolbar
      {currentPath}
      {pathBreadcrumbs}
      {canGoUp}
      {loading}
      hasConnection={Boolean(selectedConnection)}
      {hiddenCount}
      bind:editingPath
      bind:pathInput
      bind:filterQuery
      bind:showHidden
      bind:viewMode
      onNavigateUp={navigateUp}
      onLoadDirectory={(p) => loadDirectory(p)}
      onStartEditingPath={startEditingPath}
      onGoToPath={goToPath}
      onOpenNewFolder={openNewFolderModal}
      onOpenUpload={() => onOpenUpload(selectedConnection?.id ?? null, currentPath)}
    />
  {/if}

  <SftpFileList
    {isConnected}
    {loading}
    {errorMsg}
    {selectedConnection}
    {currentPath}
    {filterQuery}
    {debouncedFilterQuery}
    {viewMode}
    {filteredEntries}
    {hiddenCount}
    {canGoUp}
    {selectedPath}
    {copiedPath}
    {downloadingPaths}
    onRetry={() => loadDirectory(currentPath)}
    onConnect={handleConnectClick}
    onClearFilter={() => (filterQuery = "")}
    onShowHidden={() => (showHidden = true)}
    onNavigateUp={navigateUp}
    onLoadDirectory={(p) => loadDirectory(p)}
    onSelectPath={(p) => (selectedPath = p)}
    onEntryClick={handleEntryClick}
    onDownload={handleDownload}
    onCopyPath={copyPath}
    onOpenRename={openRenameModal}
    onOpenDelete={openDeleteModal}
  />

  {#if isConnected}
    <footer class="flex h-8 shrink-0 items-center justify-between gap-4 border-t border-border-subtle px-6 text-xs text-muted">
      <span class="tabular-nums">
        {summary.dirs} {summary.dirs === 1 ? "folder" : "folders"} · {summary.files} {summary.files === 1 ? "file" : "files"} · {formatBytes(summary.totalSize)}
        {#if filterQuery.trim()}
          · {filteredEntries.length} shown
        {/if}
      </span>
      <span class="truncate font-mono" title={currentPath}>{currentPath}</span>
    </footer>
  {/if}
</div>

<SftpModals
  {currentPath}
  bind:showNewFolderModal
  bind:newFolderName
  bind:newFolderError
  {creatingFolder}
  onCreateFolder={handleCreateFolder}
  bind:renameTarget
  bind:renameValue
  bind:renameError
  {renaming}
  onRename={handleRename}
  bind:deleteTarget
  {deleting}
  onDelete={handleDelete}
/>
