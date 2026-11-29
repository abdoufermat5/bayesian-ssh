<script lang="ts">
  import {
    BarChart3,
    Copy,
    CopyPlus,
    FolderOpen,
    Pencil,
    Share2,
    SquareTerminal,
    Trash2,
  } from "lucide-svelte";
  import type { Connection } from "$lib/types";
  import { hostKeys, hostLabel } from "$lib/components/hosts/HostActions.svelte";
  import FloatingMenu from "$lib/components/terminal/FloatingMenu.svelte";

  interface Props {
    conn: Connection;
    x: number;
    y: number;
    connectingDisabled: boolean;
    showFiles: boolean;
    teamName: string | null;
    onClose: () => void;
    onConnect: () => void;
    onFiles: () => void;
    onCopy: () => void;
    onEdit: () => void;
    onDuplicate: () => void;
    onWhyRank: () => void;
    onShare: () => void;
    onDelete: () => void;
  }

  let {
    conn,
    x,
    y,
    connectingDisabled,
    showFiles,
    teamName,
    onClose,
    onConnect,
    onFiles,
    onCopy,
    onEdit,
    onDuplicate,
    onWhyRank,
    onShare,
    onDelete,
  }: Props = $props();
</script>

<FloatingMenu
  {x}
  {y}
  label="Actions for {conn.name}"
  {onClose}
>
  <button
    type="button"
    role="menuitem"
    class="menu-item"
    disabled={connectingDisabled}
    onclick={onConnect}
  >
    <SquareTerminal size={14} aria-hidden="true" />
    <span class="min-w-0 flex-1 truncate">{hostLabel("host-connect")}</span>
    <kbd class="kbd" aria-hidden="true">{hostKeys("host-connect")}</kbd>
  </button>
  {#if showFiles}
    <button
      type="button"
      role="menuitem"
      class="menu-item"
      onclick={onFiles}
    >
      <FolderOpen size={14} aria-hidden="true" />
      <span class="min-w-0 flex-1 truncate">{hostLabel("host-files")}</span>
      <kbd class="kbd" aria-hidden="true">{hostKeys("host-files")}</kbd>
    </button>
  {/if}
  <div class="menu-separator" role="separator"></div>
  <button
    type="button"
    role="menuitem"
    class="menu-item"
    onclick={onCopy}
  >
    <Copy size={14} aria-hidden="true" />
    <span class="min-w-0 flex-1 truncate">{hostLabel("host-copy")}</span>
    <kbd class="kbd" aria-hidden="true">{hostKeys("host-copy")}</kbd>
  </button>
  <button
    type="button"
    role="menuitem"
    class="menu-item"
    onclick={onEdit}
  >
    <Pencil size={14} aria-hidden="true" />
    <span class="min-w-0 flex-1 truncate">{hostLabel("host-edit")}</span>
    <kbd class="kbd" aria-hidden="true">{hostKeys("host-edit")}</kbd>
  </button>
  <button
    type="button"
    role="menuitem"
    class="menu-item"
    onclick={onDuplicate}
  >
    <CopyPlus size={14} aria-hidden="true" />
    <span class="min-w-0 flex-1 truncate">Duplicate</span>
  </button>
  <button
    type="button"
    role="menuitem"
    class="menu-item"
    onclick={onWhyRank}
  >
    <BarChart3 size={14} aria-hidden="true" />
    <span class="min-w-0 flex-1 truncate">Why this rank?</span>
  </button>
  <button
    type="button"
    role="menuitem"
    class="menu-item"
    onclick={onShare}
  >
    <Share2 size={14} aria-hidden="true" />
    <span class="min-w-0 flex-1 truncate">{teamName ? `Update in ${teamName}` : hostLabel("host-share")}</span>
    <kbd class="kbd" aria-hidden="true">{hostKeys("host-share")}</kbd>
  </button>
  <div class="menu-separator" role="separator"></div>
  <button
    type="button"
    role="menuitem"
    class="menu-item menu-item-danger"
    onclick={onDelete}
  >
    <Trash2 size={14} aria-hidden="true" />
    <span class="min-w-0 flex-1 truncate">{hostLabel("host-delete")}</span>
    <kbd class="kbd" aria-hidden="true">{hostKeys("host-delete")}</kbd>
  </button>
</FloatingMenu>
