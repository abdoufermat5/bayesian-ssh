<script lang="ts">
  import {
    ArrowUp,
    Check,
    ChevronRight,
    Copy,
    Download,
    Eye,
    EyeOff,
    File,
    FileArchive,
    FileCode,
    FileSymlink,
    FileText,
    Folder,
    FolderPlus,
    HardDrive,
    Image,
    LayoutGrid,
    List,
    Pencil,
    RefreshCw,
    Search,
    Trash2,
    Upload,
    X,
  } from "lucide-svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import type { Connection, UploadFinishedPayload } from "$lib/types";
  import CustomSelect from "$lib/components/ui/CustomSelect.svelte";
  import ModalShell from "$lib/components/ui/ModalShell.svelte";
  import { appState } from "$lib/stores/appState.svelte";
  import { notify } from "$lib/stores/notifications.svelte";
  import { pendingFilesRequest, takeFilesRequest } from "$lib/stores/filesHost.svelte";
  import { formatBytes } from "$lib/utils/format";
  import { copyTextWithFallback } from "$lib/utils/clipboard";

  export interface RemoteFileEntry {
    name: string;
    path: string;
    is_dir: boolean;
    size: number;
    permissions: string;
    modified: string;
  }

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

  // Windowed rendering for large directories (>100 entries) so 1,000+ file folders stay smooth.
  const WINDOW_THRESHOLD = 100;
  const LIST_ROW_ESTIMATE_PX = 38;
  const LIST_OVERSCAN = 16;
  const GRID_PAGE_SIZE = 120;

  let scrollHost = $state<HTMLDivElement | null>(null);
  let scrollTop = $state(0);
  let viewportHeight = $state(600);
  let gridRenderLimit = $state(GRID_PAGE_SIZE);

  $effect(() => {
    const el = scrollHost;
    if (!el) return;
    viewportHeight = el.clientHeight || 600;
    const ro = new ResizeObserver(() => {
      viewportHeight = el.clientHeight || 600;
    });
    ro.observe(el);
    return () => ro.disconnect();
  });

  function handleBodyScroll(e: Event) {
    const el = e.currentTarget as HTMLDivElement;
    scrollTop = el.scrollTop;
    if (
      viewMode === "grid" &&
      filteredEntries.length > gridRenderLimit &&
      el.scrollTop + el.clientHeight >= el.scrollHeight - 400
    ) {
      gridRenderLimit = Math.min(filteredEntries.length, gridRenderLimit + GRID_PAGE_SIZE);
    }
  }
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

  const quickBookmarks = [
    { label: "Root", path: "/" },
    { label: "Home", path: "~" },
    { label: "Web", path: "/var/www" },
    { label: "Config", path: "/etc" },
    { label: "Logs", path: "/var/log" },
    { label: "Temp", path: "/tmp" },
  ];

  /** Leading segment that cannot be navigated above ("/", "~" or "."). */
  function pathRoot(path: string): string {
    if (path === "~" || path.startsWith("~/")) return "~";
    if (path.startsWith("/")) return "/";
    return ".";
  }

  function parentOf(path: string): string | null {
    const root = pathRoot(path);
    const rest = (root === "/" ? path : path.slice(root.length)).split("/").filter(Boolean);
    if (rest.length === 0) return null;
    rest.pop();
    if (rest.length === 0) return root;
    return root === "/" ? "/" + rest.join("/") : `${root}/${rest.join("/")}`;
  }

  function joinRemotePath(dir: string, name: string): string {
    if (dir === "/") return `/${name}`;
    return `${dir.replace(/\/+$/, "")}/${name}`;
  }

  function siblingPath(entryPath: string, newName: string): string {
    const parent = parentOf(entryPath);
    return joinRemotePath(parent ?? currentPath, newName);
  }

  function validateEntryName(raw: string): string | null {
    const trimmed = raw.trim();
    if (!trimmed) return "Name is required";
    if (trimmed.includes("/") || trimmed.includes("..")) {
      return 'Name cannot contain "/" or ".."';
    }
    return null;
  }

  const pathBreadcrumbs = $derived.by(() => {
    const root = pathRoot(currentPath);
    const crumbs = [{ label: root === "/" ? "/" : root, path: root }];
    const rest = (root === "/" ? currentPath : currentPath.slice(root.length)).split("/").filter(Boolean);
    let acc = root === "/" ? "" : root;
    for (const part of rest) {
      acc += "/" + part;
      crumbs.push({ label: part, path: acc });
    }
    return crumbs;
  });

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

  $effect(() => {
    // Reset scroll/grid window when directory, filter, or layout changes.
    void currentPath;
    void debouncedFilterQuery;
    void viewMode;
    gridRenderLimit = GRID_PAGE_SIZE;
    if (scrollHost) scrollHost.scrollTop = 0;
    scrollTop = 0;
  });

  const isWindowedList = $derived(viewMode === "list" && filteredEntries.length > WINDOW_THRESHOLD);
  const windowStart = $derived(
    isWindowedList ? Math.max(0, Math.floor(scrollTop / LIST_ROW_ESTIMATE_PX) - LIST_OVERSCAN) : 0,
  );
  const windowEnd = $derived(
    isWindowedList
      ? Math.min(
          filteredEntries.length,
          Math.ceil((scrollTop + viewportHeight) / LIST_ROW_ESTIMATE_PX) + LIST_OVERSCAN,
        )
      : filteredEntries.length,
  );
  const renderedListEntries = $derived(
    isWindowedList ? filteredEntries.slice(windowStart, windowEnd) : filteredEntries,
  );
  const renderedGridEntries = $derived(
    filteredEntries.length > WINDOW_THRESHOLD
      ? filteredEntries.slice(0, gridRenderLimit)
      : filteredEntries,
  );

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
        toPath: siblingPath(renameTarget.path, newName),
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

  const CODE_EXT = new Set(["js", "ts", "py", "rs", "go", "json", "yaml", "yml", "toml", "html", "css", "sh", "conf", "ini"]);
  const ARCHIVE_EXT = new Set(["zip", "tar", "gz", "tgz", "bz2", "xz", "7z", "zst"]);
  const IMAGE_EXT = new Set(["png", "jpg", "jpeg", "svg", "webp", "gif"]);
  const TEXT_EXT = new Set(["txt", "md", "log", "csv"]);

  function getFileIcon(entry: RemoteFileEntry) {
    if (entry.is_dir) return Folder;
    if (entry.permissions.startsWith("l")) return FileSymlink;
    const ext = entry.name.includes(".") ? entry.name.split(".").pop()!.toLowerCase() : "";
    if (CODE_EXT.has(ext)) return FileCode;
    if (ARCHIVE_EXT.has(ext)) return FileArchive;
    if (IMAGE_EXT.has(ext)) return Image;
    if (TEXT_EXT.has(ext)) return FileText;
    return File;
  }

  function focusOnMount(node: HTMLInputElement) {
    node.focus();
    node.select();
  }
</script>

{#snippet entryActions(entry: RemoteFileEntry)}
  {@const isDownloading = Boolean(downloadingPaths[entry.path])}
  <div class="row-actions shrink-0 {isDownloading ? '!opacity-100' : ''}">
    {#if !entry.is_dir}
      <button
        type="button"
        class="btn-icon btn-icon-sm"
        disabled={isDownloading}
        onclick={(e) => {
          e.stopPropagation();
          handleDownload(entry);
        }}
        ondblclick={(e) => e.stopPropagation()}
        aria-label="Download {entry.name}"
        title={isDownloading ? `Downloading ${entry.name}…` : "Download"}
      >
        {#if isDownloading}
          <span class="spinner size-3"></span>
        {:else}
          <Download size={14} />
        {/if}
      </button>
    {/if}
    <button
      type="button"
      class="btn-icon btn-icon-sm"
      onclick={(e) => {
        e.stopPropagation();
        copyPath(entry.path);
      }}
      ondblclick={(e) => e.stopPropagation()}
      aria-label="Copy remote path"
      title="Copy remote path"
    >
      {#if copiedPath === entry.path}
        <Check size={14} class="text-success" />
      {:else}
        <Copy size={14} />
      {/if}
    </button>
    <button
      type="button"
      class="btn-icon btn-icon-sm"
      onclick={(e) => {
        e.stopPropagation();
        openRenameModal(entry);
      }}
      ondblclick={(e) => e.stopPropagation()}
      aria-label="Rename {entry.name}"
      title="Rename"
    >
      <Pencil size={14} />
    </button>
    <button
      type="button"
      class="btn-icon btn-icon-sm btn-icon-danger"
      onclick={(e) => {
        e.stopPropagation();
        openDeleteModal(entry);
      }}
      ondblclick={(e) => e.stopPropagation()}
      aria-label="Delete {entry.name}"
      title="Delete"
    >
      <Trash2 size={14} />
    </button>
  </div>
{/snippet}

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
    <div class="view-toolbar pt-3 pb-2">
      <button
        type="button"
        class="btn-icon"
        onclick={navigateUp}
        disabled={!canGoUp || loading}
        aria-label="Parent directory"
        title="Parent directory"
      >
        <ArrowUp size={14} />
      </button>

      {#if editingPath}
        <form
          class="flex min-w-[200px] flex-1 items-center gap-1"
          onsubmit={(event) => {
            event.preventDefault();
            goToPath();
          }}
        >
          <input
            type="text"
            class="input input-mono"
            bind:value={pathInput}
            aria-label="Remote path"
            spellcheck="false"
            autocomplete="off"
            use:focusOnMount
            onkeydown={(e) => {
              if (e.key === "Escape") {
                e.preventDefault();
                editingPath = false;
              }
            }}
          />
          <button
            type="button"
            class="btn-icon shrink-0"
            onclick={() => (editingPath = false)}
            aria-label="Cancel path edit"
            title="Cancel"
          >
            <X size={14} />
          </button>
        </form>
      {:else}
        <div
          class="flex h-8 min-w-[200px] flex-1 items-center gap-0.5 rounded-md border border-border-control bg-surface-input pl-1 pr-0.5 transition-colors duration-fast hover:border-border-strong"
        >
          <nav class="flex min-w-0 flex-1 items-center gap-0.5 overflow-x-auto scrollbar-none" aria-label="Path">
            {#each pathBreadcrumbs as crumb, i (crumb.path)}
              {#if i > 0}
                <ChevronRight size={14} class="shrink-0 text-faint" />
              {/if}
              <button
                type="button"
                class="h-6 shrink-0 cursor-pointer whitespace-nowrap rounded-sm px-1.5 font-mono text-xs transition-colors hover:bg-surface-hover hover:text-primary {i === pathBreadcrumbs.length - 1 ? 'text-primary' : 'text-muted'}"
                aria-current={i === pathBreadcrumbs.length - 1 ? "location" : undefined}
                onclick={() => loadDirectory(crumb.path)}
              >
                {crumb.label}
              </button>
            {/each}
          </nav>
          <button
            type="button"
            class="btn-icon btn-icon-sm"
            onclick={startEditingPath}
            aria-label="Edit path"
            title="Type a path"
          >
            <Pencil size={14} />
          </button>
        </div>
      {/if}

      <button
        type="button"
        class="btn-icon"
        onclick={() => loadDirectory(currentPath)}
        disabled={loading}
        aria-label="Refresh"
        title="Refresh"
      >
        <RefreshCw size={14} class={loading ? "animate-spin" : ""} />
      </button>

      <button
        type="button"
        class="btn btn-secondary btn-sm shrink-0"
        disabled={!selectedConnection || loading}
        title="Create a new folder in {currentPath}"
        onclick={openNewFolderModal}
      >
        <FolderPlus size={14} />
        New folder
      </button>

      <button
        type="button"
        class="btn btn-secondary btn-sm shrink-0"
        disabled={!selectedConnection}
        title="Upload files to this host"
        onclick={() => onOpenUpload(selectedConnection?.id ?? null, currentPath)}
      >
        <Upload size={14} />
        Upload
      </button>

      <label class="search-box w-44 shrink-0">
        <Search size={14} class="shrink-0" />
        <input
          type="text"
          placeholder="Filter files"
          bind:value={filterQuery}
          spellcheck="false"
          autocomplete="off"
        />
        {#if filterQuery}
          <button
            type="button"
            class="btn-icon btn-icon-sm -mr-1"
            onclick={() => (filterQuery = "")}
            aria-label="Clear filter"
          >
            <X size={14} />
          </button>
        {/if}
      </label>

      <button
        type="button"
        class="btn btn-ghost btn-sm shrink-0"
        onclick={() => (showHidden = !showHidden)}
        aria-pressed={showHidden}
        title={showHidden ? "Hide dotfiles" : "Show dotfiles"}
      >
        {#if showHidden}<Eye size={14} />{:else}<EyeOff size={14} />{/if}
        Hidden files
        {#if !showHidden && hiddenCount > 0}<span class="count">{hiddenCount}</span>{/if}
      </button>

      <div class="segmented shrink-0" role="group" aria-label="Layout">
        <button
          type="button"
          class="segmented-item {viewMode === 'list' ? 'segmented-item-active' : ''}"
          onclick={() => (viewMode = "list")}
          aria-pressed={viewMode === "list"}
          aria-label="List layout"
          title="List"
        >
          <List size={14} />
        </button>
        <button
          type="button"
          class="segmented-item {viewMode === 'grid' ? 'segmented-item-active' : ''}"
          onclick={() => (viewMode = "grid")}
          aria-pressed={viewMode === "grid"}
          aria-label="Grid layout"
          title="Grid"
        >
          <LayoutGrid size={14} />
        </button>
      </div>
    </div>

    <div
      class="flex shrink-0 items-center gap-1 overflow-x-auto px-6 pb-2.5 scrollbar-none"
      role="group"
      aria-label="Go to"
    >
      {#each quickBookmarks as bm (bm.path)}
        {@const active = currentPath === bm.path}
        <button
          type="button"
          class="inline-flex h-6 shrink-0 cursor-pointer items-center rounded-sm px-2 font-mono text-2xs transition-colors duration-fast {active
            ? 'bg-surface-active font-medium text-primary'
            : 'text-muted hover:bg-surface-hover hover:text-primary'}"
          onclick={() => loadDirectory(bm.path)}
          aria-current={active ? "location" : undefined}
          title="{bm.label} ({bm.path})"
        >
          {bm.path}
        </button>
      {/each}
    </div>
  {/if}

  <div class="view-body" bind:this={scrollHost} onscroll={handleBodyScroll}>
    {#if errorMsg}
      <div class="alert alert-error mb-3" role="alert">
        <div class="flex min-w-0 flex-1 flex-col gap-0.5">
          <span class="alert-title">
            {isConnected ? "Couldn't read this directory" : `Couldn't connect to ${selectedConnection?.name ?? "host"}`}
          </span>
          <span class="break-all font-mono">{errorMsg}</span>
        </div>
        <button
          type="button"
          class="btn btn-secondary btn-sm shrink-0"
          onclick={() => loadDirectory(currentPath)}
          disabled={loading}
        >
          Retry
        </button>
      </div>
    {/if}

    {#if loading && (viewMode === "list" || !isConnected)}
      <div class="table-wrap" role="status" aria-busy="true" aria-label="Loading directory">
        <table class="data-table table-fixed">
          <thead>
            <tr>
              <th>Name</th>
              <th class="w-[96px] text-right">Size</th>
              <th class="hidden w-[148px] md:table-cell">Modified</th>
              <th class="hidden w-[120px] sm:table-cell">Permissions</th>
              <th class="w-[128px]"><span class="sr-only">Actions</span></th>
            </tr>
          </thead>
          <tbody>
            {#each [62, 48, 70, 40, 55, 66, 44, 58] as w, i (i)}
              <tr>
                <td>
                  <div class="flex items-center gap-2.5">
                    <div class="skeleton size-3.5 shrink-0"></div>
                    <div class="skeleton h-3" style="width: {w}%"></div>
                  </div>
                </td>
                <td><div class="skeleton ml-auto h-3 w-10"></div></td>
                <td class="hidden md:table-cell"><div class="skeleton h-3 w-24"></div></td>
                <td class="hidden sm:table-cell"><div class="skeleton h-3 w-20"></div></td>
                <td></td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {:else if loading}
      <div class="grid grid-cols-[repeat(auto-fill,minmax(220px,1fr))] gap-2" aria-busy="true">
        {#each Array(9) as _, i (i)}
          <div class="card flex items-center gap-3 px-3 py-2.5">
            <div class="skeleton size-4 shrink-0"></div>
            <div class="flex flex-1 flex-col gap-1.5">
              <div class="skeleton h-3 w-3/4"></div>
              <div class="skeleton h-2.5 w-1/2"></div>
            </div>
          </div>
        {/each}
      </div>
    {:else if errorMsg}
      <!-- The alert above is the whole state; a stale listing would mislead. -->
    {:else if !isConnected}
      <div class="empty-state h-full">
        <div class="empty-state-icon"><HardDrive size={18} /></div>
        {#if selectedConnection}
          <div class="empty-state-title">Connect to {selectedConnection.name} to browse its files.</div>
          <div class="empty-state-action">
            <button type="button" class="btn btn-secondary" onclick={handleConnectClick}>
              Connect to {selectedConnection.name}
            </button>
          </div>
        {:else}
          <div class="empty-state-title">Add a host first, then come back to browse its files.</div>
        {/if}
      </div>
    {:else if filteredEntries.length === 0}
      <div class="empty-state h-full">
        <div class="empty-state-icon"><Folder size={18} /></div>
        {#if filterQuery.trim()}
          <div class="empty-state-title">No files in {currentPath} match “{filterQuery.trim()}”.</div>
          <div class="empty-state-action">
            <button type="button" class="btn btn-secondary" onclick={() => (filterQuery = "")}>Clear filter</button>
          </div>
        {:else if hiddenCount > 0}
          <div class="empty-state-title">Only hidden files here ({hiddenCount}).</div>
          <div class="empty-state-action">
            <button type="button" class="btn btn-secondary" onclick={() => (showHidden = true)}>Show hidden files</button>
          </div>
        {:else}
          <div class="empty-state-title">This folder is empty.</div>
          {#if canGoUp}
            <div class="empty-state-action">
              <button type="button" class="btn btn-secondary" onclick={navigateUp}>
                <ArrowUp size={14} />
                Parent directory
              </button>
            </div>
          {/if}
        {/if}
      </div>
    {:else if viewMode === "list"}
      <div class="table-wrap">
        <table class="data-table table-fixed">
          <thead>
            <tr>
              <th>Name</th>
              <th class="w-[96px] text-right">Size</th>
              <th class="hidden w-[148px] md:table-cell">Modified</th>
              <th class="hidden w-[120px] sm:table-cell">Permissions</th>
              <th class="w-[128px]"><span class="sr-only">Actions</span></th>
            </tr>
          </thead>
          <tbody>
            {#if isWindowedList && windowStart > 0}
              <tr aria-hidden="true" style="height: {windowStart * LIST_ROW_ESTIMATE_PX}px">
                <td colspan="5" class="p-0 border-0"></td>
              </tr>
            {/if}
            {#each renderedListEntries as entry (entry.path)}
              {@const Icon = getFileIcon(entry)}
              {@const selected = selectedPath === entry.path}
              <tr
                class="cursor-default"
                class:is-selected={selected}
                data-selected={selected ? "true" : undefined}
                onclick={() => (selectedPath = entry.path)}
                ondblclick={() => entry.is_dir && loadDirectory(entry.path)}
              >
                <td>
                  <button
                    type="button"
                    class="flex w-full min-w-0 cursor-pointer items-center gap-2.5 text-left"
                    onclick={(e) => handleEntryClick(entry, e)}
                    ondblclick={(e) => e.stopPropagation()}
                    title={entry.is_dir ? `Open ${entry.name}` : entry.name}
                  >
                    <Icon size={14} class="shrink-0 {entry.is_dir ? 'text-secondary' : 'text-muted'}" />
                    <span class="truncate {entry.is_dir ? 'font-medium text-primary' : 'text-primary'}">{entry.name}</span>
                  </button>
                </td>
                <td class="text-right font-mono text-xs tabular-nums {entry.is_dir ? 'text-muted' : 'text-secondary'}">
                  {entry.is_dir ? "—" : formatBytes(entry.size)}
                </td>
                <td class="hidden truncate text-xs text-muted tabular-nums md:table-cell">{entry.modified || "—"}</td>
                <td class="hidden truncate font-mono text-xs text-muted sm:table-cell">{entry.permissions || "—"}</td>
                <td>{@render entryActions(entry)}</td>
              </tr>
            {/each}
            {#if isWindowedList && windowEnd < filteredEntries.length}
              <tr aria-hidden="true" style="height: {(filteredEntries.length - windowEnd) * LIST_ROW_ESTIMATE_PX}px">
                <td colspan="5" class="p-0 border-0"></td>
              </tr>
            {/if}
          </tbody>
        </table>
      </div>
    {:else}
      <div class="grid grid-cols-[repeat(auto-fill,minmax(220px,1fr))] gap-2">
        {#each renderedGridEntries as entry (entry.path)}
          {@const Icon = getFileIcon(entry)}
          {@const selected = selectedPath === entry.path}
          <div
            class="card card-interactive group flex min-w-0 items-center gap-1 py-2 pl-3 pr-1.5 {selected ? 'card-selected' : ''}"
          >
            <button
              type="button"
              class="flex min-w-0 flex-1 cursor-pointer items-center gap-2.5 text-left"
              onclick={(e) => handleEntryClick(entry, e)}
              ondblclick={(e) => e.stopPropagation()}
              title={entry.is_dir ? `Open ${entry.name}` : entry.name}
            >
              <Icon size={16} class="shrink-0 {entry.is_dir ? 'text-secondary' : 'text-muted'}" />
              <span class="flex min-w-0 flex-col">
                <span class="truncate text-sm text-primary {entry.is_dir ? 'font-medium' : ''}">{entry.name}</span>
                <span class="truncate font-mono text-2xs text-muted">
                  {entry.is_dir ? "Folder" : formatBytes(entry.size)} · {entry.permissions || "—"}
                </span>
              </span>
            </button>
            {@render entryActions(entry)}
          </div>
        {/each}
      </div>
    {/if}
  </div>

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

{#if showNewFolderModal}
  <ModalShell
    open={true}
    title="New folder"
    onClose={() => !creatingFolder && (showNewFolderModal = false)}
    width="sm"
  >
    <form class="flex min-h-0 flex-1 flex-col" onsubmit={handleCreateFolder}>
      <div class="modal-header">
        <div class="min-w-0">
          <h2 class="modal-title">New folder</h2>
          <p class="modal-subtitle truncate font-mono" title={currentPath}>{currentPath}</p>
        </div>
        <button
          type="button"
          class="modal-close"
          disabled={creatingFolder}
          onclick={() => (showNewFolderModal = false)}
          aria-label="Close"
        >
          <X size={16} />
        </button>
      </div>

      <div class="modal-body flex flex-col gap-3">
        <div class="field">
          <label for="sftp-new-folder-name" class="field-label">Folder name</label>
          <input
            id="sftp-new-folder-name"
            type="text"
            class="input input-mono {newFolderError ? 'input-invalid' : ''}"
            bind:value={newFolderName}
            oninput={() => (newFolderError = null)}
            placeholder="releases"
            spellcheck="false"
            autocomplete="off"
            disabled={creatingFolder}
            data-autofocus
          />
          {#if newFolderError}
            <span class="field-error">{newFolderError}</span>
          {:else}
            <span class="field-hint truncate">
              Will create <span class="font-mono">{joinRemotePath(currentPath, newFolderName.trim() || "…")}</span>
            </span>
          {/if}
        </div>
      </div>

      <div class="modal-footer">
        <button
          type="button"
          class="btn btn-secondary"
          disabled={creatingFolder}
          onclick={() => (showNewFolderModal = false)}
        >
          Cancel
        </button>
        <button type="submit" class="btn btn-primary" disabled={creatingFolder || !newFolderName.trim()}>
          {#if creatingFolder}
            <span class="spinner size-3"></span>
            Creating…
          {:else}
            Create folder
          {/if}
        </button>
      </div>
    </form>
  </ModalShell>
{/if}

{#if renameTarget}
  <ModalShell
    open={true}
    title="Rename {renameTarget.is_dir ? 'folder' : 'file'}"
    onClose={() => !renaming && (renameTarget = null)}
    width="sm"
  >
    <form class="flex min-h-0 flex-1 flex-col" onsubmit={handleRename}>
      <div class="modal-header">
        <div class="min-w-0">
          <h2 class="modal-title">Rename {renameTarget.is_dir ? "folder" : "file"}</h2>
          <p class="modal-subtitle truncate font-mono" title={renameTarget.path}>{renameTarget.path}</p>
        </div>
        <button
          type="button"
          class="modal-close"
          disabled={renaming}
          onclick={() => (renameTarget = null)}
          aria-label="Close"
        >
          <X size={16} />
        </button>
      </div>

      <div class="modal-body flex flex-col gap-3">
        <div class="field">
          <label for="sftp-rename-input" class="field-label">New name</label>
          <input
            id="sftp-rename-input"
            type="text"
            class="input input-mono {renameError ? 'input-invalid' : ''}"
            bind:value={renameValue}
            oninput={() => (renameError = null)}
            spellcheck="false"
            autocomplete="off"
            disabled={renaming}
            data-autofocus
          />
          {#if renameError}
            <span class="field-error">{renameError}</span>
          {:else}
            <span class="field-hint truncate">
              New path: <span class="font-mono">{siblingPath(renameTarget.path, renameValue.trim() || "…")}</span>
            </span>
          {/if}
        </div>
      </div>

      <div class="modal-footer">
        <button
          type="button"
          class="btn btn-secondary"
          disabled={renaming}
          onclick={() => (renameTarget = null)}
        >
          Cancel
        </button>
        <button type="submit" class="btn btn-primary" disabled={renaming || !renameValue.trim()}>
          {#if renaming}
            <span class="spinner size-3"></span>
            Renaming…
          {:else}
            Rename
          {/if}
        </button>
      </div>
    </form>
  </ModalShell>
{/if}

{#if deleteTarget}
  <ModalShell
    open={true}
    title="Delete {deleteTarget.is_dir ? 'folder' : 'file'}?"
    onClose={() => !deleting && (deleteTarget = null)}
    width="sm"
  >
    <div class="modal-header">
      <h2 class="modal-title break-words">Delete {deleteTarget.is_dir ? "folder" : "file"}?</h2>
      <button
        type="button"
        class="modal-close"
        disabled={deleting}
        onclick={() => (deleteTarget = null)}
        aria-label="Close"
      >
        <X size={16} />
      </button>
    </div>

    <div class="modal-body flex flex-col gap-2.5">
      <div class="code-block max-h-40 whitespace-pre-wrap break-all">{deleteTarget.path}</div>
      <p class="m-0 text-xs leading-relaxed text-muted">
        {#if deleteTarget.is_dir}
          Folders must be empty to be deleted. This can't be undone.
        {:else}
          This permanently deletes the remote file and can't be undone.
        {/if}
      </p>
    </div>

    <div class="modal-footer">
      <button
        type="button"
        class="btn btn-secondary"
        disabled={deleting}
        onclick={() => (deleteTarget = null)}
        data-autofocus
      >
        Cancel
      </button>
      <button type="button" class="btn btn-danger" disabled={deleting} onclick={handleDelete}>
        {#if deleting}
          <span class="spinner size-3"></span>
          Deleting…
        {:else}
          Delete
        {/if}
      </button>
    </div>
  </ModalShell>
{/if}
