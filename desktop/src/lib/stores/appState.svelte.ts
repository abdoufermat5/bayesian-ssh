import { tick } from "svelte";
import { invoke } from "@tauri-apps/api/core";
import type {
  AiHandoff,
  AppTab,
  Connection,
  ConnectionStats,
  DesktopSettings,
  EnvInfo,
  OnboardingPayload,
  SessionHistoryEntry,
  WorkspaceInfo,
} from "$lib/types";
import { notify } from "$lib/stores/notifications.svelte";
import { refreshTeamsAttention, startTeamsAttentionPoller } from "$lib/stores/teamsAttention.svelte";
import { applyTheme, applyDensity, normalizeTheme } from "$lib/utils/theme";
import { isTerminalFocused } from "$lib/utils/terminal-focus";
import { VIEW_ORDER } from "$lib/shortcuts";
import { viewEnabled } from "$lib/viewMeta";
import { registerConsoleHandoffOpener, showAiReports } from "$lib/stores/ai.svelte";
import { copyTextWithFallback } from "$lib/utils/clipboard";
import { registerSettingsGetter, setTerminalSmartCopy } from "$lib/utils/terminal-options";
import {
  closeAllTabs,
  connectSSH,
  type ConnectOptions,
  dockPopoutSession,
  fitActiveTerminal,
  focusActiveTerminal,
  focusPopoutSession,
  getTerminalState,
  initTerminalListeners,
  popOutDetachedSession,
  reattachSession,
  sanitizeNonExecutingCommand,
  setTabHandoffContext,
  terminateAllDetachedSessions,
  terminateDetachedSession,
  terminatePopoutSession,
} from "$lib/stores/terminal.svelte";
import {
  applyThemeToAllTerminals,
  getTerminalFontSize,
  updateTerminalFontSize,
} from "$lib/stores/terminal-appearance.svelte";
import {
  acquireKerberosTicket,
  closeKerberosModal,
  consumePendingConnection,
  formatKerberosRemaining,
  getKerberosHealth,
  getKerberosState,
  getLiveRemainingSeconds,
  openKerberosModal,
  renewKerberosTicket,
  resetKerberosWarnings,
  startKerberosMonitoring,
  stopKerberosMonitoring,
} from "$lib/stores/kerberos.svelte";
import {
  refreshCertExpiryAttention,
  resetCertExpiryAttention,
  startCertExpiryMonitoring,
} from "$lib/stores/certAttention.svelte";

const terminalState = getTerminalState();
const kerberosState = getKerberosState();

/** Rebuild the tray menu in the background; never blocks the UI flow. */
function refreshTray() {
  invoke("refresh_tray_menu").catch((e) => console.error("Failed to refresh tray menu", e));
}

/** True while any modal dialog is open (ours or a shared ModalShell/palette). */
function hasOpenDialog(): boolean {
  return document.querySelector('[role="dialog"][aria-modal="true"], [role="alertdialog"]') !== null;
}

/** The view a digit key opens, or null. */
function digitView(key: string): AppTab | null {
  if (!/^[1-9]$/.test(key)) return null;
  return VIEW_ORDER[Number(key) - 1] ?? null;
}

export class AppStateStore {
  activeTab = $state<AppTab>("connections");
  // Server data is always replaced wholesale, never mutated in place:
  // $state.raw skips deep proxying of every host/history row.
  environments = $state.raw<EnvInfo[]>([]);
  activeEnv = $state("default");
  connections = $state.raw<Connection[]>([]);
  /** Every host of the active profile, ignoring the Hosts search box and tag
   *  chip. Feeds the palette, launchers and pickers that need the full set. */
  allConnections = $state.raw<Connection[]>([]);
  searchQuery = $state("");
  selectedTag = $state<string | null>(null);
  stats = $state.raw<ConnectionStats | null>(null);
  history = $state.raw<SessionHistoryEntry[]>([]);

  sidebarCollapsed = $state(false);
  selectedHostIndex = $state(0);

  showModal = $state(false);
  isEditing = $state(false);
  modalConnectionId = $state("");
  modalName = $state("");
  modalHost = $state("");
  modalUser = $state("");
  modalPort = $state(22);
  modalUseKerberos = $state(false);
  modalForwardAgent = $state(false);
  modalBastion = $state("");
  modalBastionUser = $state("");
  modalKeyPath = $state("");
  modalTagsString = $state("");

  showEnvModal = $state(false);
  newEnvName = $state("");

  copiedId = $state<string | null>(null);
  justDuplicatedId = $state<string | null>(null);

  showDeleteConfirm = $state(false);
  deleteTarget = $state<{
    title?: string;
    confirmLabel?: string;
    warning?: string;
    label: string;
    subtitle: string;
    onConfirm: () => Promise<void>;
  } | null>(null);

  agentActive = $state(false);
  agentSocket = $state<string | null>(null);
  agentKeys = $state<string[]>([]);
  showAgentModal = $state(false);
  showSessionManager = $state(false);
  kerberosLoading = $state(false);
  kerberosError = $state<string | null>(null);
  showOnboarding = $state(false);
  isInitializing = $state(true);

  workspace = $state<WorkspaceInfo>({
    active_env: "default",
    config_root: "",
    env_dir: "",
    config_path: "",
    database_path: "",
    ssh_config_path: "",
    default_user: "root",
    default_port: 22,
    search_mode: "bayesian",
    log_level: "info",
    auto_save_history: true,
    max_history_size: 1000,
  });

  settings = $state<DesktopSettings>({
    theme: "dark",
    density: "comfortable",
    auto_start_agent: false,
    custom_agent_socket: "",
    kerberos_warn_minutes: 15,
    monitor_kerberos: true,
    default_user: "root",
    default_port: 22,
    fuzzy_search: false,
    default_key_path: "",
    timezone: "system",
    terminal_font_family: "JetBrains Mono, Fira Code, Cascadia Code, Ubuntu Mono, DejaVu Sans Mono, Liberation Mono, Consolas, monospace",
    terminal_font_size: 13,
    terminal_line_height: 1.18,
    terminal_cursor_style: "block",
    terminal_cursor_blink: true,
    terminal_copy_on_select: false,
    terminal_smart_copy: false,
    terminal_scrollback: 10000,
    sftp_show_hidden_files: true,
    sftp_default_remote_path: "/",
    enable_sftp: true,
    record_sessions: false,
    record_tags: [],
  });

  // Tags across the whole profile (stats are unfiltered), so the tag bar
  // doesn't shrink while a search or tag filter is active.
  allTags = $derived.by(() => {
    const tagsSet = new Set<string>(Object.keys(this.stats?.by_tag ?? {}));
    this.allConnections.forEach((c) => c.tags.forEach((t) => tagsSet.add(t)));
    return Array.from(tagsSet).sort();
  });

  kerberosHealth = $derived(
    getKerberosHealth(getLiveRemainingSeconds(), this.settings.kerberos_warn_minutes),
  );
  kerberosRemainingLabel = $derived(formatKerberosRemaining(getLiveRemainingSeconds()));
  /** Kerberos is opt-in: its indicator and expiry warnings only matter once a
   *  connection authenticates with it (new connections inherit the
   *  "Kerberos by default" setting, so it is covered too). */
  kerberosInUse = $derived(this.allConnections.some((conn) => conn.use_kerberos));

  showTerminalsPanel = $derived(
    this.activeTab === "terminals" ||
      terminalState.count > 0 ||
      terminalState.externalSessionCount > 0,
  );

  promptDelete(
    label: string,
    subtitle: string,
    onConfirm: () => Promise<void>,
    options?: { title?: string; confirmLabel?: string; warning?: string },
  ) {
    this.deleteTarget = { label, subtitle, onConfirm, ...options };
    this.showDeleteConfirm = true;
  }

  confirmDelete = async () => {
    if (!this.deleteTarget) return;
    this.showDeleteConfirm = false;
    try {
      await this.deleteTarget.onConfirm();
    } catch (e: unknown) {
      notify(String(e), "error");
    } finally {
      this.deleteTarget = null;
    }
  }

  loadCoreData = async () => {
    try {
      await Promise.all([
        invoke<EnvInfo[]>("list_environments").then((envs) => (this.environments = envs)),
        this.loadWorkspace(),
        this.loadConnections(),
        this.loadStats(),
        this.loadSettings(),
      ]);
    } catch (e: unknown) {
      notify(String(e), "error");
    }
  }

  loadBackgroundData = () => {
    void this.loadHistory();
    void this.loadAgentStatus().then(() => {
      if (this.settings.auto_start_agent && !this.agentActive) {
        void this.triggerStartAgent();
      }
    });
    refreshTray();
    // Idempotent; also re-checks after a profile switch reloads the data.
    startTeamsAttentionPoller();
    void refreshTeamsAttention(true);
    startCertExpiryMonitoring({
      shouldWarn: () => !this.showOnboarding,
    });
  }

  loadData = async () => {
    await this.loadCoreData();
    this.syncKerberosMonitoring();
    this.loadBackgroundData();
  }

  loadWorkspace = async () => {
    try {
      this.workspace = await invoke("get_workspace_info");
      this.activeEnv = this.workspace.active_env;
    } catch (e) {
      console.error("Failed to load workspace info", e);
    }
  }

  checkOnboarding = async (): Promise<boolean> => {
    try {
      const needsSetup = await invoke<boolean>("needs_onboarding");
      this.showOnboarding = needsSetup;
      return needsSetup;
    } catch (e) {
      console.error("Failed to check onboarding state", e);
      return false;
    }
  }

  saveWorkspaceConfig = async () => {
    try {
      await invoke("save_workspace_config", {
        update: {
          default_user: this.settings.default_user,
          default_port: this.settings.default_port,
          ssh_config_path: this.workspace.ssh_config_path || "",
          search_mode: this.settings.fuzzy_search ? "fuzzy" : "bayesian",
          log_level: this.workspace.log_level,
          auto_save_history: this.workspace.auto_save_history,
          max_history_size: this.workspace.max_history_size,
        },
      });
      await this.loadWorkspace();
      notify("Workspace settings saved", "success");
    } catch (e: unknown) {
      notify(`Failed to save workspace: ${e}`, "error");
    }
  }

  browseSshConfig = async (): Promise<string | null> => {
    try {
      const selected = await invoke<string | null>("pick_ssh_config_file");
      if (selected) {
        this.workspace = { ...this.workspace, ssh_config_path: selected };
        if (!this.showOnboarding) {
          await this.saveWorkspaceConfig();
        }
      }
      return selected;
    } catch (e: unknown) {
      notify(String(e), "error");
      return null;
    }
  }

  importSshConfig = async () => {
    try {
      const count = await invoke<number>("import_ssh_config", {
        file: this.workspace.ssh_config_path || null,
      });
      await this.loadConnections();
      await this.loadStats();
      refreshTray();
      notify(
        count > 0 ? `Imported ${count} host${count === 1 ? "" : "s"} from OpenSSH config` : "No new hosts to import",
        count > 0 ? "success" : "info",
      );
    } catch (e: unknown) {
      notify(`Import failed: ${e}`, "error");
    }
  }

  completeOnboarding = async (payload: OnboardingPayload) => {
    try {
      const imported = await invoke<number>("complete_onboarding", { payload });
      this.showOnboarding = false;
      await this.loadData();
      applyTheme(this.settings.theme);
      applyDensity(this.settings.density);
      if (imported > 0) {
        notify(`Setup complete — imported ${imported} host${imported === 1 ? "" : "s"}`, "success");
      } else {
        notify("Workspace ready. Add your first host whenever you like.", "success");
      }
    } catch (e: unknown) {
      notify(`Setup failed: ${e}`, "error");
    }
  }

  loadSettings = async () => {
    try {
      const loaded: Record<string, unknown> = await invoke("load_desktop_settings");
      this.settings = {
        theme: normalizeTheme((loaded.theme as string) || "dark"),
        auto_start_agent: Boolean(loaded.auto_start_agent),
        density: (loaded.density as "compact" | "comfortable" | "spacious") || "comfortable",
        custom_agent_socket: (loaded.custom_agent_socket as string) || "",
        kerberos_warn_minutes: Number(loaded.kerberos_warn_minutes) || 15,
        monitor_kerberos: loaded.monitor_kerberos !== false,
        default_user: (loaded.default_user as string) || "root",
        default_port: (loaded.default_port as number) || 22,
        fuzzy_search: Boolean(loaded.fuzzy_search),
        default_key_path: (loaded.default_key_path as string) || "",
        timezone: (loaded.timezone as string) || "system",
        terminal_font_family: (loaded.terminal_font_family as string) || "JetBrains Mono, Fira Code, Cascadia Code, Ubuntu Mono, DejaVu Sans Mono, Liberation Mono, Consolas, monospace",
        terminal_font_size: Number(loaded.terminal_font_size) || 13,
        terminal_line_height: Number(loaded.terminal_line_height) || 1.18,
        terminal_cursor_style: (loaded.terminal_cursor_style as "block" | "bar" | "underline") || "block",
        terminal_cursor_blink: loaded.terminal_cursor_blink !== false,
        terminal_copy_on_select: Boolean(loaded.terminal_copy_on_select),
        terminal_smart_copy: Boolean(loaded.terminal_smart_copy),
        terminal_scrollback: Number(loaded.terminal_scrollback) || 10000,
        sftp_show_hidden_files: loaded.sftp_show_hidden_files !== false,
        sftp_default_remote_path: (loaded.sftp_default_remote_path as string) || "/",
        enable_sftp: loaded.enable_sftp !== false,
        record_sessions: Boolean(loaded.record_sessions),
        record_tags: Array.isArray(loaded.record_tags) ? (loaded.record_tags as string[]) : [],
      };
      applyTheme(this.settings.theme);
      applyDensity(this.settings.density);
      setTerminalSmartCopy(Boolean(this.settings.terminal_smart_copy));
      applyThemeToAllTerminals(this.settings);
      this.syncKerberosMonitoring();
    } catch (e) {
      console.error("Failed to load settings", e);
    }
  }

  syncKerberosMonitoring = () => {
    if (this.settings.monitor_kerberos && this.kerberosInUse) {
      startKerberosMonitoring({
        warnMinutes: this.settings.kerberos_warn_minutes,
        onWarning: this.handleKerberosWarning,
        shouldWarn: () => !this.showOnboarding && this.kerberosInUse && this.settings.monitor_kerberos,
      });
    } else {
      stopKerberosMonitoring();
      resetKerberosWarnings();
    }
  }

  saveSettings = async () => {
    applyTheme(this.settings.theme);
    applyDensity(this.settings.density);
    applyThemeToAllTerminals(this.settings);
    try {
      await invoke("save_desktop_settings", {
        settings: { ...this.settings, onboarding_complete: true },
      });
      this.syncKerberosMonitoring();
      notify("Settings saved successfully", "success");
    } catch (e: unknown) {
      notify(`Failed to save settings: ${e}`, "error");
    }
  }

  handleKerberosWarning = (message: string) => {
    if (this.showOnboarding || !this.kerberosInUse) return;
    notify(message, "info");
    invoke("send_desktop_notification", {
      title: "Kerberos Ticket Warning",
      body: message,
    }).catch((e) => console.error("Failed to send desktop notification", e));
  }

  handleThemeChange = (theme: string) => {
    this.settings.theme = theme;
    applyTheme(theme);
    void this.saveSettings();
  }
  handleDensityChange = (density: "compact" | "comfortable" | "spacious") => {
    this.settings.density = density;
    applyDensity(density);
    void this.saveSettings();
  }


  loadAgentStatus = async () => {
    try {
      const status: { active: boolean; socket_path: string | null; keys: string[] } =
        await invoke("get_agent_status");
      this.agentActive = status.active;
      this.agentSocket = status.socket_path;
      this.agentKeys = status.keys;
    } catch (e) {
      console.error("Failed to load agent status", e);
    }
  }

  triggerStartAgent = async () => {
    try {
      const status: { active: boolean; socket_path: string | null; keys: string[] } =
        await invoke("start_agent");
      this.agentActive = status.active;
      this.agentSocket = status.socket_path;
      this.agentKeys = status.keys;
      notify("SSH Agent started successfully", "success");
    } catch (e: unknown) {
      notify(`Failed to start agent: ${e}`, "error");
    }
  }

  triggerAddKey = async (keyPath: string) => {
    try {
      await invoke("add_key_to_agent", { keyPath });
      await this.loadAgentStatus();
      notify("Key added to SSH Agent successfully", "success");
    } catch (e: unknown) {
      notify(`Failed to add key: ${e}`, "error");
    }
  }

  selectAndAddKey = async () => {
    try {
      const file = await invoke<string | null>("pick_key_file");
      if (file) await this.triggerAddKey(file);
    } catch (e) {
      console.error("Failed to pick key file", e);
    }
  }

  resumePendingKerberosConnection = async () => {
    const conn = consumePendingConnection();
    if (!conn) return;
    this.activeTab = "terminals";
    await tick();
    await connectSSH(conn);
    requestAnimationFrame(() => fitActiveTerminal());
  }

  handleKerberosRenew = async (password?: string) => {
    this.kerberosLoading = true;
    this.kerberosError = null;
    try {
      const next = await renewKerberosTicket(password);
      if (next.valid) {
        notify("Kerberos ticket renewed", "success");
        await this.resumePendingKerberosConnection();
        closeKerberosModal();
      }
    } catch (e: unknown) {
      this.kerberosError = String(e);
    } finally {
      this.kerberosLoading = false;
    }
  }

  handleKerberosAcquire = async (
    principal: string,
    password: string,
    forwardable = true,
    proxiable = false,
    lifetime?: string,
    renewLifetime?: string,
  ) => {
    this.kerberosLoading = true;
    this.kerberosError = null;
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
        await this.resumePendingKerberosConnection();
        closeKerberosModal();
      }
    } catch (e: unknown) {
      this.kerberosError = String(e);
    } finally {
      this.kerberosLoading = false;
    }
  }

  // Bumped on every connections fetch so a slow, older response (e.g. for a
  // previous search query) can never overwrite a newer one.
  private connectionsRequestSeq = 0;
  // Same guard for the unfiltered list, which a search must not invalidate.
  private allConnectionsRequestSeq = 0;

  private hasConnectionFilter = () => Boolean(this.searchQuery.trim() || this.selectedTag);

  /** Reloads the Hosts list. `refreshAll` also refreshes `allConnections`; the
   *  debounced search passes false so typing never costs an extra query. */
  loadConnections = async (refreshAll = true) => {
    const seq = ++this.connectionsRequestSeq;
    const allSeq = refreshAll ? ++this.allConnectionsRequestSeq : this.allConnectionsRequestSeq;
    try {
      const filtered = this.hasConnectionFilter();
      const [result, everything] = await Promise.all([
        invoke<Connection[]>("get_connections", {
          query: this.searchQuery,
          tagFilter: this.selectedTag,
        }),
        filtered && refreshAll
          ? invoke<Connection[]>("get_connections", { query: "", tagFilter: null })
          : null,
      ]);
      if (everything && allSeq === this.allConnectionsRequestSeq) this.allConnections = everything;
      if (seq !== this.connectionsRequestSeq) return;
      this.connections = result;
      if (!filtered) {
        this.allConnectionsRequestSeq++;
        this.allConnections = result;
      }
    } catch (e: unknown) {
      notify(String(e), "error");
    }
  }

  // Debounced search: typing fires one IPC+SQLite query per keystroke
  // otherwise, which makes the UI janky with large connection lists.
  private searchTimer: ReturnType<typeof setTimeout> | null = null;

  searchConnections = () => {
    if (this.searchTimer) clearTimeout(this.searchTimer);
    this.searchTimer = setTimeout(() => {
      this.searchTimer = null;
      void this.loadConnections(false);
    }, 150);
  }

  reloadConnectionsAfterMutation = async () => {
    const seq = ++this.connectionsRequestSeq;
    const allSeq = ++this.allConnectionsRequestSeq;
    try {
      const allConnections = await invoke<Connection[]>("get_connections", {
        query: "",
        tagFilter: null,
      });
      if (allSeq === this.allConnectionsRequestSeq) this.allConnections = allConnections;

      if (this.searchQuery.trim() || this.selectedTag) {
        const filtered = await invoke<Connection[]>("get_connections", {
          query: this.searchQuery,
          tagFilter: this.selectedTag,
        });

        if (seq !== this.connectionsRequestSeq) return;
        if (filtered.length === 0 && allConnections.length > 0) {
          this.searchQuery = "";
          this.selectedTag = null;
          this.connections = allConnections;
          notify("Search cleared — the saved host no longer matches your filter", "info");
          return;
        }

        this.connections = filtered;
        return;
      }

      if (seq === this.connectionsRequestSeq) this.connections = allConnections;
    } catch (e: unknown) {
      notify(String(e), "error");
    } finally {
      void refreshCertExpiryAttention();
    }
  }

  loadStats = async () => {
    try {
      this.stats = await invoke("get_stats");
    } catch {
      // optional
    }
  }

  loadHistory = async () => {
    try {
      this.history = await invoke("get_history", { limit: 50 });
    } catch (e: unknown) {
      notify(String(e), "error");
    }
  }

  duplicateConnection = async (conn: Connection) => {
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

      await this.reloadConnectionsAfterMutation();
      await this.loadStats();
      refreshTray();

      const newIdx = this.connections.findIndex((c) => c.name === copyName && c.host === conn.host);
      if (newIdx !== -1) {
        this.selectedHostIndex = newIdx;
        this.justDuplicatedId = this.connections[newIdx].id;
        setTimeout(() => {
          this.justDuplicatedId = null;
        }, 2000);
        this.openEditModal(this.connections[newIdx]);
      }

      notify("Connection duplicated — update values below", "info");
    } catch (e: unknown) {
      notify(`Failed to duplicate: ${e}`, "error");
    }
  }

  copyToClipboard = (text: string, id: string) => {
    copyTextWithFallback(text);
    this.copiedId = id;
    setTimeout(() => {
      if (this.copiedId === id) this.copiedId = null;
    }, 1500);
    notify("SSH command copied to clipboard", "success");
  }

  switchEnv = async (envName: string) => {
    try {
      resetKerberosWarnings();
      resetCertExpiryAttention();
      await invoke("set_active_env", { name: envName });
      await this.loadData();
      notify(`Switched to profile '${envName}'`, "success");
    } catch (e: unknown) {
      notify(String(e), "error");
    }
  }

  createEnv = async () => {
    if (!this.newEnvName.trim()) return;
    try {
      await invoke("create_environment", { name: this.newEnvName.trim() });
      this.newEnvName = "";
      this.showEnvModal = false;
      await this.loadData();
      notify("Profile created successfully", "success");
    } catch (e: unknown) {
      notify(String(e), "error");
    }
  }

  deleteEnv = async (envName: string) => {
    this.promptDelete(envName, "All hosts in this profile will be permanently removed.", async () => {
      await invoke("remove_environment", { name: envName });
      await this.loadData();
      notify(`Profile '${envName}' deleted`, "success");
    });
  }

  browseKey = async () => {
    try {
      const selected = await invoke<string | null>("pick_key_file");
      if (selected) this.modalKeyPath = selected;
    } catch (e: unknown) {
      notify(String(e), "error");
    }
  }

  openSessionManager = () => {
    this.showSessionManager = true;
  }

  goToTerminals = () => {
    // Nothing to reveal without a session (open or away): the Console's home
    // is the host list.
    this.activeTab =
      terminalState.count === 0 && terminalState.externalSessionCount === 0 ? "connections" : "terminals";
    requestAnimationFrame(() => {
      fitActiveTerminal();
      focusActiveTerminal();
    });
  }

  handleSessionReattach = async (sessionId: string) => {
    try {
      await reattachSession(sessionId);
      this.showSessionManager = false;
      this.goToTerminals();
    } catch (e: unknown) {
      notify(String(e), "error");
    }
  }

  handleSessionDock = async (sessionId: string) => {
    try {
      await dockPopoutSession(sessionId);
      this.showSessionManager = false;
      this.goToTerminals();
    } catch (e: unknown) {
      notify(String(e), "error");
    }
  }

  handleTerminateAllSessions = async () => {
    await terminateAllDetachedSessions();
    for (const session of [...terminalState.popoutSessions]) {
      await terminatePopoutSession(session.id);
    }
  }

  openAddModal = () => {
    this.isEditing = false;
    this.modalConnectionId = "";
    this.modalName = "";
    this.modalHost = "";
    this.modalUser = "";
    this.modalPort = 22;
    this.modalUseKerberos = false;
    this.modalForwardAgent = false;
    this.modalBastion = "";
    this.modalBastionUser = "";
    this.modalKeyPath = "";
    this.modalTagsString = "";
    this.showModal = true;
  }

  openEditModal = (conn: Connection) => {
    this.isEditing = true;
    this.modalConnectionId = conn.id;
    this.modalName = conn.name;
    this.modalHost = conn.host;
    this.modalUser = conn.user;
    this.modalPort = conn.port;
    this.modalUseKerberos = conn.use_kerberos;
    this.modalForwardAgent = conn.forward_agent;
    this.modalBastion = conn.bastion || "";
    this.modalBastionUser = conn.bastion_user || "";
    this.modalKeyPath = conn.key_path || "";
    this.modalTagsString = conn.tags.join(", ");
    this.showModal = true;
  }

  saveConnection = async () => {
    if (!this.modalName.trim() || !this.modalHost.trim()) {
      notify("Name and Host are required.", "error");
      return;
    }

    const tags = this.modalTagsString
      .split(",")
      .map((t) => t.trim())
      .filter((t) => t.length > 0);

    const payload = {
      name: this.modalName.trim(),
      host: this.modalHost.trim(),
      user: this.modalUser.trim() || null,
      port: this.modalPort || null,
      kerberos: this.modalUseKerberos || null,
      forwardAgent: this.modalForwardAgent,
      bastion: this.modalBastion.trim() || null,
      bastionUser: this.modalBastionUser.trim() || null,
      keyPath: this.modalKeyPath.trim() || null,
      tags,
    };

    try {
      if (this.isEditing) {
        await invoke("edit_connection", {
          id: this.modalConnectionId,
          ...payload,
          user: this.modalUser,
          port: this.modalPort,
          kerberos: this.modalUseKerberos,
          forwardAgent: this.modalForwardAgent,
        });
        notify("Host updated successfully", "success");
      } else {
        await invoke("add_connection", payload);
        notify("Host added successfully", "success");
      }
      this.showModal = false;
      await this.reloadConnectionsAfterMutation();
      await this.loadStats();
      refreshTray();
    } catch (e: unknown) {
      notify(String(e), "error");
    }
  }

  deleteConnection = async (conn: Connection) => {
    this.promptDelete(conn.name, `${conn.user}@${conn.host}:${conn.port}`, async () => {
      await invoke("remove_connection", { idOrName: conn.id });
      notify(`'${conn.name}' removed`, "success");
      await this.loadConnections();
      await this.loadStats();
      refreshTray();
    });
  }

  handleConnect = async (conn: Connection, options: ConnectOptions = {}) => {
    this.activeTab = "terminals";
    await tick();
    try {
      await connectSSH(conn, options);
      requestAnimationFrame(() => fitActiveTerminal());
    } catch (e: unknown) {
      notify(String(e), "error");
    }
  }

  openHandoffInConsole = async (handoff: AiHandoff): Promise<boolean> => {
    const conn =
      this.allConnections.find((c) => c.name === handoff.host) ??
      this.allConnections.find((c) => c.host === handoff.host) ??
      this.allConnections.find(
        (c) =>
          c.name.toLowerCase() === handoff.host.toLowerCase() ||
          c.host.toLowerCase() === handoff.host.toLowerCase(),
      );
    if (!conn) {
      notify(`Could not find saved host "${handoff.host}" for handoff.`, "error");
      return false;
    }
    this.activeTab = "terminals";
    await tick();
    try {
      const tabId = await connectSSH(conn);
      if (tabId) {
        setTabHandoffContext(tabId, {
          handoffId: handoff.id,
          agent: handoff.agent,
          host: handoff.host,
          summary: handoff.summary,
          cwd: handoff.cwd ?? null,
          suggestedCommand: handoff.suggested_command
            ? sanitizeNonExecutingCommand(handoff.suggested_command)
            : null,
          prefilled: false,
        });
      }
      requestAnimationFrame(() => fitActiveTerminal());
      return Boolean(tabId);
    } catch (e: unknown) {
      notify(String(e), "error");
      return false;
    }
  };

  handleTabChange = (tab: AppTab) => {
    // The Console replaced the separate Terminals view: with no open session
    // its "terminals" state is the host list, so land on connections.
    this.activeTab = tab === "terminals" && terminalState.count === 0 ? "connections" : tab;
    if (this.activeTab === "history") {
      void this.loadHistory();
    }
  }

  /** Show the AI view on its reports (optionally one run). */
  openAiReports = (runId?: string) => {
    showAiReports(runId);
    this.handleTabChange("ai");
  };

  terminateAllSessions = async () => {
    let count: number;
    try {
      count = await closeAllTabs();
    } catch (e: unknown) {
      notify(`Failed to close sessions: ${e}`, "error");
      return;
    }
    if (count === 0) return;

    await this.loadHistory();
    await this.loadStats();
    notify(`Closed ${count} active session${count === 1 ? "" : "s"}`, "success");
  }

  requestCloseAllSessions = () => {
    const count = terminalState.totalSessionCount;
    if (count === 0) return;

    if (count === 1) {
      void this.terminateAllSessions();
      return;
    }

    this.promptDelete(
      `${count} active or detached sessions`,
      "Every open SSH terminal will be disconnected immediately.",
      this.terminateAllSessions,
      {
        title: "Close all sessions",
        confirmLabel: "Close all",
        warning: "Unsaved work in remote shells may be lost.",
      },
    );
  }

  requestQuitApp = () => {
    const count = terminalState.totalSessionCount;
    const quit = async () => {
      try {
        await invoke("quit_app");
      } catch (e: unknown) {
        notify(`Failed to quit: ${e}`, "error");
      }
    };

    if (count === 0) {
      void quit();
      return;
    }

    this.promptDelete(
      "Bayesian SSH",
      count === 1
        ? "1 active session will be closed and the application will exit."
        : `${count} active sessions will be closed and the application will exit.`,
      quit,
      {
        title: "Quit application",
        confirmLabel: "Quit",
        warning: "Unsaved work in remote shells may be lost.",
      },
    );
  }

  handleGlobalKeydown = (e: KeyboardEvent) => {
    if (this.showOnboarding) return;

    const isEditing =
      document.activeElement?.tagName === "INPUT" ||
      document.activeElement?.tagName === "TEXTAREA" ||
      document.activeElement?.getAttribute("contenteditable") === "true";

    // Escape closes open modals or clears search
    if (e.key === "Escape") {
      if (this.showModal || this.showEnvModal || this.showAgentModal || this.showDeleteConfirm) {
        this.showModal = false;
        this.showEnvModal = false;
        this.showAgentModal = false;
        this.showDeleteConfirm = false;
        return;
      }
      if (this.searchQuery) {
        this.searchQuery = "";
        (document.activeElement as HTMLElement)?.blur();
        return;
      }
    }

    if (this.showModal || this.showEnvModal || this.showAgentModal || this.showDeleteConfirm || hasOpenDialog()) {
      return;
    }

    // Settings: Ctrl/Cmd+, from anywhere, including text fields and terminals.
    if ((e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && (e.key === "," || e.code === "Comma")) {
      e.preventDefault();
      this.handleTabChange("settings");
      return;
    }

    if (this.activeTab === "terminals" && !isTerminalFocused()) {
      if ((e.ctrlKey || e.metaKey) && (e.key === "=" || e.key === "+")) {
        e.preventDefault();
        updateTerminalFontSize(getTerminalFontSize() + 1);
        return;
      }
      if ((e.ctrlKey || e.metaKey) && e.key === "-") {
        e.preventDefault();
        updateTerminalFontSize(getTerminalFontSize() - 1);
        return;
      }
      if ((e.ctrlKey || e.metaKey) && e.key === "0") {
        e.preventDefault();
        updateTerminalFontSize(13);
        return;
      }
    }

    // Focus the host filter: '/' (when not editing input & not in terminal).
    // Ctrl/Cmd+K opens the command palette; that is handled in +page.svelte.
    if (!isTerminalFocused() && e.key === "/" && !isEditing) {
      e.preventDefault();
      const searchInput = document.querySelector(".search-input") as HTMLInputElement;
      if (searchInput) {
        searchInput.focus();
        searchInput.select();
      }
      return;
    }

    // Open Add Connection Modal: 'N' / 'n' (when not editing input & not in terminal) OR 'Ctrl+N' / 'Cmd+N'
    if (
      !isTerminalFocused() &&
      (((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "n") ||
        ((e.key === "n" || e.key === "N") && !isEditing))
    ) {
      e.preventDefault();
      this.openAddModal();
      return;
    }

    // View digits follow VIEW_ORDER; never while typing, in a terminal or in a dialog.
    if (!isTerminalFocused() && !isEditing && !e.ctrlKey && !e.metaKey && !e.altKey) {
      const view = digitView(e.key);
      if (view && viewEnabled(view, this.settings)) {
        e.preventDefault();
        this.handleTabChange(view);
        return;
      }
    }
  };
}

export const appState = new AppStateStore();
registerSettingsGetter(() => appState.settings);
registerConsoleHandoffOpener((handoff) => appState.openHandoffInConsole(handoff));
