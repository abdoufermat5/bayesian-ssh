//! Framework-agnostic desktop core engine for Bayesian SSH v3.

pub mod ai_control;
pub mod app_core;
pub mod bayesian;
pub mod broadcast;
pub mod credentials_live;
pub mod events;
pub mod files;
pub mod osc;
pub mod pair_client;
pub mod pair_ops;
pub mod recorder;
pub mod replay_player;
pub(crate) mod runtime;
pub mod scheduler_live;
pub mod settings_store;
pub mod sftp;
pub mod terminal;
pub mod theme;
pub mod topology;
pub mod transports_live;
pub mod trust_live;
pub mod tunnels_live;
pub mod update_live;

pub use ai_control::{
    AiControlPlane, AiSynthesisState, AuditChainSummary, AuditLogLine, CommandSandboxPreview,
    LiveActivityItem, LiveAiRun, LiveAiSnapshot, LiveApprovalItem, LiveGrantItem, LiveHandoffItem,
    McpClientStatus, PolicySummary, analyze_command_against_policy,
};
pub use app_core::{
    AiProposalItem, AppCore, BatchHostOutput, ConnectionInput, FleetItem, PqcReadinessSummary,
    ReplayEntry, SessionHistoryItem, SnippetEntry, SourceAsyncUpdate, SourceSummaryItem,
    TunnelEntry, WorkspaceSummary, WorkspaceSwitchImpact,
};
pub use bayesian::{ExtendedBayesianEngine, PredictedAction};
pub use bayesian_ssh::services::inventory::discover::{DetectedSource, SourceTestResult};
pub use bayesian_ssh::services::update::{APP_INFO, AppInfo, InstallMethod, ReleaseInfo};
pub use broadcast::{
    BroadcastController, BroadcastDiffEntry, BroadcastDiffSummary, BroadcastTarget,
};
pub use credentials_live::{
    VaultStatusSnapshot, cached_secrets_for_connection, cached_secrets_for_host,
};
pub use events::{CoreEvent, EventBus, OverlayKind, PqcBadge, ToastLevel, WorkspaceMode};
pub use files::{FileEntry, LocalFileBrowser};
pub use osc::{
    CommandBlock, OscEvent, OscProgress, OscTracker, ProgressState, ShellRunState,
    is_likely_interactive_command,
};
pub use pair_client::{PairClientConfig, PairClientHandle, PairConnectionStatus};
pub use pair_ops::{PairOpsSession, PairOpsState, PairPeer, PeerRole};
pub use recorder::LiveSessionRecorder;
pub use replay_player::{ReplayMarker, ReplayPlayer};
pub use scheduler_live::{LiveScheduler, ScheduledJobView, SchedulerSnapshot};
pub use settings_store::{
    CursorStyleSetting, DefaultMuxMode, DockItemId, EnabledModules, Osc52Policy,
    PersistedGuiSettings, PqcPolicySetting, RightClickAction, TerminalBehaviorConfig,
    UpdateChannelSetting, WorkspacePreset,
};
pub use sftp::{
    RemoteSftpEntry, RemoteSftpSnapshot, RemoteSftpState, TransferDirection, TransferJob,
    TransferStatus,
};
pub use terminal::{
    GridPoint, SessionManager, TerminalCellSnapshot, TerminalCursorShape, TerminalGridSnapshot,
    TerminalModeFlags, TerminalSearchMatch, TerminalSessionSummary,
};
pub use theme::{GpuEffectsConfig, RgbaColor, ThemeId, ThemePalette};
pub use topology::{EdgeKind, NodeKind, TopologyEdge, TopologyGraph, TopologyNode};
pub use transports_live::{ExternalTransportRegistry, TransportProtocol};
pub use trust_live::{
    AuthIdentitySnapshot, PqcScanProgress, TeamsVaultSnapshot, TrustSnapshot, TrustWorkbenchState,
};
pub use tunnels_live::{LiveTunnelManager, LiveTunnelStatus};
pub use update_live::{
    LiveUpdater, UpdateStateSnapshot, UpdateUiStatus, open_external_url, spawn_restarted_app,
};
