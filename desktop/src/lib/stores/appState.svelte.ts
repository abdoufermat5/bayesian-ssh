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
import { applyTheme, applyDensity } from "$lib/utils/theme";
import { registerConsoleHandoffOpener, showAiReports } from "$lib/stores/ai.svelte";
import { registerSettingsGetter } from "$lib/utils/terminal-options";
import { type ConnectOptions, getTerminalState } from "$lib/stores/terminal.svelte";
import {
  formatKerberosRemaining,
  getKerberosHealth,
  getLiveRemainingSeconds,
} from "$lib/stores/kerberos.svelte";
import { startCertExpiryMonitoring } from "$lib/stores/certAttention.svelte";
import {
  createDefaultDesktopSettings,
  createDefaultWorkspaceInfo,
  refreshTray,
  type DeleteTarget,
} from "./app-state/defaults";
import {
  browseSshConfig,
  checkOnboarding,
  completeOnboarding,
  handleKerberosAcquire,
  handleKerberosRenew,
  handleKerberosWarning,
  importSshConfig,
  loadAgentStatus,
  loadSettings,
  loadWorkspace,
  resumePendingKerberosConnection,
  saveSettings,
  saveWorkspaceConfig,
  selectAndAddKey,
  syncKerberosMonitoring,
  triggerAddKey,
  triggerStartAgent,
} from "./app-state/workspace";
import {
  browseKey,
  copyToClipboard,
  createConnectionsTracker,
  createEnv,
  deleteConnection,
  deleteEnv,
  duplicateConnection,
  loadConnections,
  loadHistory,
  loadStats,
  openAddModal,
  openEditModal,
  reloadConnectionsAfterMutation,
  saveConnection,
  searchConnections,
  switchEnv,
} from "./app-state/connections";
import {
  goToTerminals,
  handleConnect,
  handleGlobalKeydown,
  handleSessionDock,
  handleSessionReattach,
  handleTerminateAllSessions,
  openHandoffInConsole,
  requestCloseAllSessions,
  requestQuitApp,
  terminateAllSessions,
} from "./app-state/sessions-shortcuts";

const terminalState = getTerminalState();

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
  deleteTarget = $state<DeleteTarget | null>(null);

  agentActive = $state(false);
  agentSocket = $state<string | null>(null);
  agentKeys = $state<string[]>([]);
  showAgentModal = $state(false);
  showSessionManager = $state(false);
  kerberosLoading = $state(false);
  kerberosError = $state<string | null>(null);
  showOnboarding = $state(false);
  isInitializing = $state(true);

  workspace = $state<WorkspaceInfo>(createDefaultWorkspaceInfo());
  settings = $state<DesktopSettings>(createDefaultDesktopSettings());

  private readonly connectionsTracker = createConnectionsTracker();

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
  };

  loadCoreData = async () => {
    try {
      await Promise.all([
        invoke<EnvInfo[]>("list_environments").then((envs) => (this.environments = envs)),
        this.loadWorkspace(),
        this.loadConnections(),
        this.loadStats(),
        this.loadSettings(),
      ]);
      this.syncKerberosMonitoring();
    } catch (e: unknown) {
      notify(String(e), "error");
    }
  };

  loadBackgroundData = () => {
    if (this.activeTab === "history") {
      void this.loadHistory();
    }
    void this.loadAgentStatus().then(() => {
      if (this.settings.auto_start_agent && !this.agentActive) {
        void this.triggerStartAgent();
      }
    });
    refreshTray();
    // Start poller once; only force-refresh if already running (e.g. profile switch).
    if (!startTeamsAttentionPoller()) {
      void refreshTeamsAttention(true);
    }
    startCertExpiryMonitoring({
      shouldWarn: () => !this.showOnboarding,
    });
  };

  loadData = async () => {
    await this.loadCoreData();
    this.loadBackgroundData();
  };

  loadWorkspace = () => loadWorkspace(this);
  checkOnboarding = () => checkOnboarding(this);
  saveWorkspaceConfig = () => saveWorkspaceConfig(this);
  browseSshConfig = () => browseSshConfig(this);
  importSshConfig = () => importSshConfig(this);
  completeOnboarding = (payload: OnboardingPayload) => completeOnboarding(this, payload);
  loadSettings = () => loadSettings(this);
  syncKerberosMonitoring = () => syncKerberosMonitoring(this);
  saveSettings = () => saveSettings(this);
  handleKerberosWarning = (message: string) => handleKerberosWarning(this, message);

  handleThemeChange = (theme: string) => {
    this.settings.theme = theme;
    applyTheme(theme);
    void this.saveSettings();
  };

  handleDensityChange = (density: "compact" | "comfortable" | "spacious") => {
    this.settings.density = density;
    applyDensity(density);
    void this.saveSettings();
  };

  loadAgentStatus = () => loadAgentStatus(this);
  triggerStartAgent = () => triggerStartAgent(this);
  triggerAddKey = (keyPath: string) => triggerAddKey(this, keyPath);
  selectAndAddKey = () => selectAndAddKey(this);
  resumePendingKerberosConnection = () => resumePendingKerberosConnection(this);
  handleKerberosRenew = (password?: string) => handleKerberosRenew(this, password);
  handleKerberosAcquire = (
    principal: string,
    password: string,
    forwardable = true,
    proxiable = false,
    lifetime?: string,
    renewLifetime?: string,
  ) => handleKerberosAcquire(this, principal, password, forwardable, proxiable, lifetime, renewLifetime);

  loadConnections = (refreshAll = true) => loadConnections(this, this.connectionsTracker, refreshAll);
  searchConnections = () => searchConnections(this, this.connectionsTracker);
  reloadConnectionsAfterMutation = () => reloadConnectionsAfterMutation(this, this.connectionsTracker);
  loadStats = () => loadStats(this);
  loadHistory = () => loadHistory(this);
  duplicateConnection = (conn: Connection) => duplicateConnection(this, conn);
  copyToClipboard = (text: string, id: string) => copyToClipboard(this, text, id);
  switchEnv = (envName: string) => switchEnv(this, envName);
  createEnv = () => createEnv(this);
  deleteEnv = (envName: string) => deleteEnv(this, envName);
  browseKey = () => browseKey(this);

  openSessionManager = () => {
    this.showSessionManager = true;
  };

  goToTerminals = () => goToTerminals(this);
  handleSessionReattach = (sessionId: string) => handleSessionReattach(this, sessionId);
  handleSessionDock = (sessionId: string) => handleSessionDock(this, sessionId);
  handleTerminateAllSessions = () => handleTerminateAllSessions();

  openAddModal = () => openAddModal(this);
  openEditModal = (conn: Connection) => openEditModal(this, conn);
  saveConnection = () => saveConnection(this);
  deleteConnection = (conn: Connection) => deleteConnection(this, conn);

  handleConnect = (conn: Connection, options: ConnectOptions = {}) => handleConnect(this, conn, options);
  openHandoffInConsole = (handoff: AiHandoff) => openHandoffInConsole(this, handoff);

  handleTabChange = (tab: AppTab) => {
    // The Console replaced the separate Terminals view: with no open session
    // its "terminals" state is the host list, so land on connections.
    this.activeTab = tab === "terminals" && terminalState.count === 0 ? "connections" : tab;
    if (this.activeTab === "history") {
      void this.loadHistory();
    }
  };

  /** Show the AI view on its reports (optionally one run). */
  openAiReports = (runId?: string) => {
    showAiReports(runId);
    this.handleTabChange("ai");
  };

  terminateAllSessions = () => terminateAllSessions(this);
  requestCloseAllSessions = () => requestCloseAllSessions(this);
  requestQuitApp = () => requestQuitApp(this);
  handleGlobalKeydown = (e: KeyboardEvent) => handleGlobalKeydown(this, e);
}

export const appState = new AppStateStore();
registerSettingsGetter(() => appState.settings);
registerConsoleHandoffOpener((handoff) => appState.openHandoffInConsole(handoff));
