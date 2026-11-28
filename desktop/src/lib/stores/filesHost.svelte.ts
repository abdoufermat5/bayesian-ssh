/** One-shot navigation requests for the Files (SFTP) view. */

import { appState } from "$lib/stores/appState.svelte";
import { isSafeRemotePath } from "$lib/utils/terminal-safety";

export interface FilesJumpRequest {
  connectionId: string;
  /** Optional directory to open immediately; `null` keeps the view's default path. */
  initialPath: string | null;
}

let pending = $state<FilesJumpRequest | null>(null);

/** Ask the Files view to select this connection (and optional initial path); caller switches to the sftp tab. */
export function requestFilesHost(connectionId: string, initialPath?: string | null) {
  const safePath = initialPath && isSafeRemotePath(initialPath) ? initialPath : null;
  pending = { connectionId, initialPath: safePath };
}

/**
 * Open the Files view directly at `connectionId` and `initialPath`, falling back
 * gracefully to remote `$HOME` (`"~"`) when `initialPath` is null/absent/unsafe.
 */
export function openFilesAt(connectionId: string, initialPath?: string | null) {
  const safePath = initialPath && isSafeRemotePath(initialPath) ? initialPath : "~";
  pending = { connectionId, initialPath: safePath };
  appState.activeTab = "sftp";
}

/** Returns and clears the pending host/path jump request. */
export function takeFilesRequest(): FilesJumpRequest | null {
  const req = pending;
  pending = null;
  return req;
}

export function pendingFilesRequest(): FilesJumpRequest | null {
  return pending;
}

/** Returns and clears only the pending connection id (backward-compatible helper). */
export function takeFilesHost(): string | null {
  return takeFilesRequest()?.connectionId ?? null;
}

export function pendingFilesHost(): string | null {
  return pending?.connectionId ?? null;
}
