import { invoke } from "@tauri-apps/api/core";
import type { Connection, ConnectionStats, SessionHistoryEntry } from "$lib/types";
import { notify } from "$lib/stores/notifications.svelte";
import { copyTextWithFallback } from "$lib/utils/clipboard";
import { resetKerberosWarnings } from "$lib/stores/kerberos.svelte";
import {
  refreshCertExpiryAttention,
  resetCertExpiryAttention,
} from "$lib/stores/certAttention.svelte";
import type { AppStateStore } from "../appState.svelte";
import { refreshTray } from "./defaults";
import { reloadEnvScopedStores } from "$lib/stores/env-reload";
import { setSessionActiveEnv } from "$lib/stores/session-env.svelte";
import { confirmAction } from "$lib/stores/confirm.svelte";
import { countLiveTunnels } from "$lib/stores/tunnels.svelte";

export interface ConnectionsRequestTracker {
  // Bumped on every connections fetch so a slow, older response (e.g. for a
  // previous search query) can never overwrite a newer one.
  connectionsRequestSeq: number;
  // Same guard for the unfiltered list, which a search must not invalidate.
  allConnectionsRequestSeq: number;
  // Debounced search: typing fires one IPC+SQLite query per keystroke
  // otherwise, which makes the UI janky with large connection lists.
  searchTimer: ReturnType<typeof setTimeout> | null;
}

export function createConnectionsTracker(): ConnectionsRequestTracker {
  return {
    connectionsRequestSeq: 0,
    allConnectionsRequestSeq: 0,
    searchTimer: null,
  };
}

function hasConnectionFilter(store: AppStateStore): boolean {
  return Boolean(store.searchQuery.trim() || store.selectedTag);
}

/** Reloads the Hosts list. `refreshAll` also refreshes `allConnections`; the
 *  debounced search passes false so typing never costs an extra query. */
export async function loadConnections(
  store: AppStateStore,
  tracker: ConnectionsRequestTracker,
  refreshAll = true,
) {
  const seq = ++tracker.connectionsRequestSeq;
  const allSeq = refreshAll ? ++tracker.allConnectionsRequestSeq : tracker.allConnectionsRequestSeq;
  try {
    const filtered = hasConnectionFilter(store);
    const [result, everything] = await Promise.all([
      invoke<Connection[]>("get_connections", {
        query: store.searchQuery,
        tagFilter: store.selectedTag,
      }),
      filtered && refreshAll
        ? invoke<Connection[]>("get_connections", { query: "", tagFilter: null })
        : null,
    ]);
    if (everything && allSeq === tracker.allConnectionsRequestSeq) store.allConnections = everything;
    if (seq !== tracker.connectionsRequestSeq) return;
    store.connections = result;
    if (!filtered) {
      tracker.allConnectionsRequestSeq++;
      store.allConnections = result;
    }
  } catch (e: unknown) {
    notify(String(e), "error");
  }
}

export function searchConnections(store: AppStateStore, tracker: ConnectionsRequestTracker) {
  if (tracker.searchTimer) clearTimeout(tracker.searchTimer);
  tracker.searchTimer = setTimeout(() => {
    tracker.searchTimer = null;
    void store.loadConnections(false);
  }, 150);
}

export async function reloadConnectionsAfterMutation(
  store: AppStateStore,
  tracker: ConnectionsRequestTracker,
) {
  const seq = ++tracker.connectionsRequestSeq;
  const allSeq = ++tracker.allConnectionsRequestSeq;
  try {
    const allConnections = await invoke<Connection[]>("get_connections", {
      query: "",
      tagFilter: null,
    });
    if (allSeq === tracker.allConnectionsRequestSeq) store.allConnections = allConnections;

    if (store.searchQuery.trim() || store.selectedTag) {
      const filtered = await invoke<Connection[]>("get_connections", {
        query: store.searchQuery,
        tagFilter: store.selectedTag,
      });

      if (seq !== tracker.connectionsRequestSeq) return;
      if (filtered.length === 0 && allConnections.length > 0) {
        store.searchQuery = "";
        store.selectedTag = null;
        store.connections = allConnections;
        notify("Search cleared — the saved host no longer matches your filter", "info");
        return;
      }

      store.connections = filtered;
      return;
    }

    if (seq === tracker.connectionsRequestSeq) store.connections = allConnections;
  } catch (e: unknown) {
    notify(String(e), "error");
  } finally {
    void refreshCertExpiryAttention();
  }
}

export async function loadStats(store: AppStateStore) {
  try {
    store.stats = await invoke<ConnectionStats>("get_stats");
  } catch {
    // optional
  }
}

export async function loadHistory(store: AppStateStore) {
  try {
    store.history = await invoke<SessionHistoryEntry[]>("get_history", { limit: 50 });
  } catch (e: unknown) {
    notify(String(e), "error");
  }
}

export async function duplicateConnection(store: AppStateStore, conn: Connection) {
  try {
    const copyName = `${conn.name} (Copy)`;
    await invoke("add_connection", {
      name: copyName,
      host: conn.host,
      user: conn.user,
      port: conn.port,
      kerberos: conn.use_kerberos,
      forwardAgent: conn.forward_agent,
      bastion: conn.bastion || null,
      bastionUser: conn.bastion_user || null,
      keyPath: conn.key_path || null,
      tags: [...conn.tags],
    });

    await store.reloadConnectionsAfterMutation();
    await store.loadStats();
    refreshTray();

    const newIdx = store.connections.findIndex((c) => c.name === copyName && c.host === conn.host);
    if (newIdx !== -1) {
      store.selectedHostIndex = newIdx;
      store.justDuplicatedId = store.connections[newIdx].id;
      setTimeout(() => {
        store.justDuplicatedId = null;
      }, 2000);
      store.openEditModal(store.connections[newIdx]);
    }

    notify("Connection duplicated — update values below", "info");
  } catch (e: unknown) {
    notify(`Failed to duplicate: ${e}`, "error");
  }
}

export function copyToClipboard(store: AppStateStore, text: string, id: string) {
  copyTextWithFallback(text);
  store.copiedId = id;
  setTimeout(() => {
    if (store.copiedId === id) store.copiedId = null;
  }, 1500);
  notify("SSH command copied to clipboard", "success");
}

export async function switchEnv(store: AppStateStore, envName: string) {
  try {
    const liveSessions = await invoke<number>("count_active_sessions").catch(() => 0);
    const liveTunnels = countLiveTunnels();
    if (liveSessions > 0 || liveTunnels > 0) {
      const parts = [];
      if (liveSessions > 0) {
        parts.push(`${liveSessions} live session${liveSessions === 1 ? "" : "s"}`);
      }
      if (liveTunnels > 0) {
        parts.push(`${liveTunnels} tunnel${liveTunnels === 1 ? "" : "s"}`);
      }
      const ok = await confirmAction(
        "Switch profile?",
        `${parts.join(" and ")} will keep running from the current profile. Switch to '${envName}' anyway?`,
        "Switch profile",
      );
      if (!ok) return;
    }
    resetKerberosWarnings();
    resetCertExpiryAttention();
    await invoke("set_active_env", { name: envName });
    setSessionActiveEnv(envName);
    store.searchQuery = "";
    store.selectedTag = null;
    store.selectedHostIndex = 0;
    await store.loadData();
    setSessionActiveEnv(store.activeEnv);
    await reloadEnvScopedStores();
    notify(`Switched to profile '${envName}'`, "success");
  } catch (e: unknown) {
    notify(String(e), "error");
  }
}

export async function createEnv(store: AppStateStore) {
  if (!store.newEnvName.trim()) return;
  try {
    await invoke("create_environment", { name: store.newEnvName.trim() });
    store.newEnvName = "";
    store.showEnvModal = false;
    await store.loadData();
    notify("Profile created successfully", "success");
  } catch (e: unknown) {
    notify(String(e), "error");
  }
}

export async function deleteEnv(store: AppStateStore, envName: string) {
  store.promptDelete(envName, "All hosts in this profile will be permanently removed.", async () => {
    await invoke("remove_environment", { name: envName });
    await store.loadData();
    notify(`Profile '${envName}' deleted`, "success");
  });
}

export async function browseKey(store: AppStateStore) {
  try {
    const selected = await invoke<string | null>("pick_key_file");
    if (selected) store.modalKeyPath = selected;
  } catch (e: unknown) {
    notify(String(e), "error");
  }
}

export function openAddModal(store: AppStateStore) {
  store.isEditing = false;
  store.modalConnectionId = "";
  store.modalName = "";
  store.modalHost = "";
  store.modalUser = "";
  store.modalPort = 22;
  store.modalUseKerberos = false;
  store.modalForwardAgent = false;
  store.modalBastion = "";
  store.modalBastionUser = "";
  store.modalKeyPath = "";
  store.modalTagsString = "";
  store.showModal = true;
}

export function openEditModal(store: AppStateStore, conn: Connection) {
  store.isEditing = true;
  store.modalConnectionId = conn.id;
  store.modalName = conn.name;
  store.modalHost = conn.host;
  store.modalUser = conn.user;
  store.modalPort = conn.port;
  store.modalUseKerberos = conn.use_kerberos;
  store.modalForwardAgent = conn.forward_agent;
  store.modalBastion = conn.bastion || "";
  store.modalBastionUser = conn.bastion_user || "";
  store.modalKeyPath = conn.key_path || "";
  store.modalTagsString = conn.tags.join(", ");
  store.showModal = true;
}

export async function saveConnection(store: AppStateStore) {
  if (!store.modalName.trim() || !store.modalHost.trim()) {
    notify("Name and Host are required.", "error");
    return;
  }

  const tags = store.modalTagsString
    .split(",")
    .map((t) => t.trim())
    .filter((t) => t.length > 0);

  const payload = {
    name: store.modalName.trim(),
    host: store.modalHost.trim(),
    user: store.modalUser.trim() || null,
    port: store.modalPort || null,
    kerberos: store.modalUseKerberos || null,
    forwardAgent: store.modalForwardAgent,
    bastion: store.modalBastion.trim() || null,
    bastionUser: store.modalBastionUser.trim() || null,
    keyPath: store.modalKeyPath.trim() || null,
    tags,
  };

  try {
    if (store.isEditing) {
      await invoke("edit_connection", {
        id: store.modalConnectionId,
        ...payload,
        user: store.modalUser,
        port: store.modalPort,
        kerberos: store.modalUseKerberos,
        forwardAgent: store.modalForwardAgent,
      });
      notify("Host updated successfully", "success");
    } else {
      await invoke("add_connection", payload);
      notify("Host added successfully", "success");
    }
    store.showModal = false;
    await store.reloadConnectionsAfterMutation();
    await store.loadStats();
    refreshTray();
  } catch (e: unknown) {
    notify(String(e), "error");
  }
}

export async function deleteConnection(store: AppStateStore, conn: Connection) {
  store.promptDelete(conn.name, `${conn.user}@${conn.host}:${conn.port}`, async () => {
    await invoke("remove_connection", { idOrName: conn.id });
    notify(`'${conn.name}' removed`, "success");
    await store.loadConnections();
    await store.loadStats();
    refreshTray();
  });
}
