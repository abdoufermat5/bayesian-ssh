import { tick } from "svelte";
import { invoke } from "@tauri-apps/api/core";
import type { OnboardingPayload, WorkspaceInfo } from "$lib/types";
import { notify } from "$lib/stores/notifications.svelte";
import { applyTheme, applyDensity } from "$lib/utils/theme";
import { setTerminalSmartCopy } from "$lib/utils/terminal-options";
import { connectSSH, fitActiveTerminal } from "$lib/stores/terminal.svelte";
import { applyThemeToAllTerminals } from "$lib/stores/terminal-appearance.svelte";
import {
  acquireKerberosTicket,
  closeKerberosModal,
  consumePendingConnection,
  renewKerberosTicket,
  resetKerberosWarnings,
  startKerberosMonitoring,
  stopKerberosMonitoring,
} from "$lib/stores/kerberos.svelte";
import type { AppStateStore } from "../appState.svelte";
import { parseLoadedSettings, refreshTray } from "./defaults";
import { setSessionActiveEnv } from "$lib/stores/session-env.svelte";
import { reloadEnvScopedStores } from "$lib/stores/env-reload";

export async function loadWorkspace(store: AppStateStore) {
  try {
    store.workspace = await invoke<WorkspaceInfo>("get_workspace_info");
    store.activeEnv = store.workspace.active_env;
    setSessionActiveEnv(store.activeEnv);
  } catch (e) {
    console.error("Failed to load workspace info", e);
  }
}

export async function checkOnboarding(store: AppStateStore): Promise<boolean> {
  try {
    const needsSetup = await invoke<boolean>("needs_onboarding");
    store.showOnboarding = needsSetup;
    return needsSetup;
  } catch (e) {
    console.error("Failed to check onboarding state", e);
    return false;
  }
}

export async function saveWorkspaceConfig(store: AppStateStore) {
  try {
    await invoke("save_workspace_config", {
      update: {
        default_user: store.settings.default_user,
        default_port: store.settings.default_port,
        ssh_config_path: store.workspace.ssh_config_path || "",
        search_mode: store.settings.fuzzy_search ? "fuzzy" : "bayesian",
        log_level: store.workspace.log_level,
        auto_save_history: store.workspace.auto_save_history,
        max_history_size: store.workspace.max_history_size,
      },
    });
    await store.loadWorkspace();
    notify("Workspace settings saved", "success");
  } catch (e: unknown) {
    notify(`Failed to save workspace: ${e}`, "error");
  }
}

export async function browseSshConfig(store: AppStateStore): Promise<string | null> {
  try {
    const selected = await invoke<string | null>("pick_ssh_config_file");
    if (selected) {
      store.workspace = { ...store.workspace, ssh_config_path: selected };
      if (!store.showOnboarding) {
        await store.saveWorkspaceConfig();
      }
    }
    return selected;
  } catch (e: unknown) {
    notify(String(e), "error");
    return null;
  }
}

export async function importSshConfig(store: AppStateStore) {
  try {
    const count = await invoke<number>("import_ssh_config", {
      file: store.workspace.ssh_config_path || null,
    });
    await store.loadConnections();
    await store.loadStats();
    refreshTray();
    notify(
      count > 0 ? `Imported ${count} host${count === 1 ? "" : "s"} from OpenSSH config` : "No new hosts to import",
      count > 0 ? "success" : "info",
    );
  } catch (e: unknown) {
    notify(`Import failed: ${e}`, "error");
  }
}

export async function completeOnboarding(
  store: AppStateStore,
  payload: OnboardingPayload,
): Promise<string | null> {
  try {
    const imported = await invoke<number>("complete_onboarding", { payload });
    store.showOnboarding = false;
    await store.loadData();
    await reloadEnvScopedStores();
    applyTheme(store.settings.theme);
    applyDensity(store.settings.density);
    if (imported > 0) {
      notify(`Setup complete — imported ${imported} host${imported === 1 ? "" : "s"}`, "success");
    } else {
      notify("Workspace ready. Add your first host whenever you like.", "success");
    }
    return null;
  } catch (e: unknown) {
    const message = `Setup failed: ${e}`;
    notify(message, "error");
    return message;
  }
}

export async function loadSettings(store: AppStateStore) {
  try {
    const loaded: Record<string, unknown> = await invoke("load_desktop_settings");
    store.settings = parseLoadedSettings(loaded);
    applyTheme(store.settings.theme);
    applyDensity(store.settings.density);
    setTerminalSmartCopy(Boolean(store.settings.terminal_smart_copy));
    applyThemeToAllTerminals(store.settings);
    store.syncKerberosMonitoring();
  } catch (e) {
    console.error("Failed to load settings", e);
  }
}

export function syncKerberosMonitoring(store: AppStateStore) {
  if (store.settings.monitor_kerberos && store.kerberosInUse) {
    startKerberosMonitoring({
      warnMinutes: store.settings.kerberos_warn_minutes,
      onWarning: store.handleKerberosWarning,
      shouldWarn: () => !store.showOnboarding && store.kerberosInUse && store.settings.monitor_kerberos,
    });
  } else {
    stopKerberosMonitoring();
    resetKerberosWarnings();
  }
}

export async function saveSettings(store: AppStateStore) {
  applyTheme(store.settings.theme);
  applyDensity(store.settings.density);
  applyThemeToAllTerminals(store.settings);
  try {
    await invoke("save_desktop_settings", {
      settings: { ...store.settings, onboarding_complete: true },
    });
    store.syncKerberosMonitoring();
    notify("Settings saved successfully", "success");
  } catch (e: unknown) {
    notify(`Failed to save settings: ${e}`, "error");
  }
}

export function handleKerberosWarning(store: AppStateStore, message: string) {
  if (store.showOnboarding || !store.kerberosInUse) return;
  notify(message, "info");
  invoke("send_desktop_notification", {
    title: "Kerberos Ticket Warning",
    body: message,
  }).catch((e) => console.error("Failed to send desktop notification", e));
}

export async function loadAgentStatus(store: AppStateStore) {
  try {
    const status: { active: boolean; socket_path: string | null; keys: string[] } =
      await invoke("get_agent_status");
    store.agentActive = status.active;
    store.agentSocket = status.socket_path;
    store.agentKeys = status.keys;
  } catch (e) {
    console.error("Failed to load agent status", e);
  }
}

export async function triggerStartAgent(store: AppStateStore) {
  try {
    const status: { active: boolean; socket_path: string | null; keys: string[] } =
      await invoke("start_agent");
    store.agentActive = status.active;
    store.agentSocket = status.socket_path;
    store.agentKeys = status.keys;
    notify("SSH Agent started successfully", "success");
  } catch (e: unknown) {
    notify(`Failed to start agent: ${e}`, "error");
  }
}

export async function triggerAddKey(store: AppStateStore, keyPath: string) {
  try {
    await invoke("add_key_to_agent", { keyPath });
    await store.loadAgentStatus();
    notify("Key added to SSH Agent successfully", "success");
  } catch (e: unknown) {
    notify(`Failed to add key: ${e}`, "error");
  }
}

export async function selectAndAddKey(store: AppStateStore) {
  try {
    const file = await invoke<string | null>("pick_key_file");
    if (file) await store.triggerAddKey(file);
  } catch (e) {
    console.error("Failed to pick key file", e);
  }
}

export async function resumePendingKerberosConnection(store: AppStateStore) {
  const conn = consumePendingConnection();
  if (!conn) return;
  store.activeTab = "terminals";
  await tick();
  await connectSSH(conn);
  requestAnimationFrame(() => fitActiveTerminal());
}

export async function handleKerberosRenew(store: AppStateStore, password?: string) {
  store.kerberosLoading = true;
  store.kerberosError = null;
  try {
    const next = await renewKerberosTicket(password);
    if (next.valid) {
      notify("Kerberos ticket renewed", "success");
      await store.resumePendingKerberosConnection();
      closeKerberosModal();
    }
  } catch (e: unknown) {
    store.kerberosError = String(e);
  } finally {
    store.kerberosLoading = false;
  }
}

export async function handleKerberosAcquire(
  store: AppStateStore,
  principal: string,
  password: string,
  forwardable = true,
  proxiable = false,
  lifetime?: string,
  renewLifetime?: string,
) {
  store.kerberosLoading = true;
  store.kerberosError = null;
  try {
    const next = await acquireKerberosTicket(
      password,
      principal,
      forwardable,
      proxiable,
      lifetime,
      renewLifetime,
    );
    if (next.valid) {
      notify("Kerberos ticket acquired", "success");
      await store.resumePendingKerberosConnection();
      closeKerberosModal();
    }
  } catch (e: unknown) {
    store.kerberosError = String(e);
  } finally {
    store.kerberosLoading = false;
  }
}
