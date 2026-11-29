<script lang="ts">
  import { X } from "lucide-svelte";
  import ModalShell from "$lib/components/ui/ModalShell.svelte";
  import { joinRemotePath, siblingPath, type RemoteFileEntry } from "./sftpUtils";

  interface Props {
    currentPath: string;
    showNewFolderModal: boolean;
    newFolderName: string;
    newFolderError: string | null;
    creatingFolder: boolean;
    onCreateFolder: (e?: SubmitEvent) => void;
    renameTarget: RemoteFileEntry | null;
    renameValue: string;
    renameError: string | null;
    renaming: boolean;
    onRename: (e?: SubmitEvent) => void;
    deleteTarget: RemoteFileEntry | null;
    deleting: boolean;
    onDelete: () => void;
  }

  let {
    currentPath,
    showNewFolderModal = $bindable(),
    newFolderName = $bindable(),
    newFolderError = $bindable(),
    creatingFolder,
    onCreateFolder,
    renameTarget = $bindable(),
    renameValue = $bindable(),
    renameError = $bindable(),
    renaming,
    onRename,
    deleteTarget = $bindable(),
    deleting,
    onDelete,
  }: Props = $props();
</script>

{#if showNewFolderModal}
  <ModalShell
    open={true}
    title="New folder"
    onClose={() => !creatingFolder && (showNewFolderModal = false)}
    width="sm"
  >
    <form class="flex min-h-0 flex-1 flex-col" onsubmit={onCreateFolder}>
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
    <form class="flex min-h-0 flex-1 flex-col" onsubmit={onRename}>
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
              New path: <span class="font-mono">{siblingPath(renameTarget.path, currentPath, renameValue.trim() || "…")}</span>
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
      <button type="button" class="btn btn-danger" disabled={deleting} onclick={onDelete}>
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
