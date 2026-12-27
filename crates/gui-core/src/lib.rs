//! Framework-agnostic desktop core engine for Bayesian SSH v3.

pub mod app_core;
pub mod bayesian;
pub mod broadcast;
pub mod events;
pub mod files;
pub mod osc;
pub mod pair_ops;
pub mod terminal;
pub mod theme;
pub mod topology;

pub use app_core::{
    AiProposalItem, AppCore, FleetItem, PqcReadinessSummary, ReplayEntry, SnippetEntry,
    TunnelEntry, WorkspaceSummary, WorkspaceSwitchImpact,
};
pub use bayesian::{ExtendedBayesianEngine, PredictedAction};
pub use broadcast::{
    BroadcastController, BroadcastDiffEntry, BroadcastDiffSummary, BroadcastTarget,
};
pub use events::{CoreEvent, EventBus, OverlayKind, PqcBadge, ToastLevel, WorkspaceMode};
pub use files::{FileEntry, LocalFileBrowser};
pub use osc::{CommandBlock, OscEvent, OscProgress, OscTracker, ProgressState};
pub use pair_ops::{PairOpsSession, PairOpsState, PairPeer, PeerRole};
pub use terminal::{
    SessionManager, TerminalCellSnapshot, TerminalGridSnapshot, TerminalSessionSummary,
};
pub use theme::{GpuEffectsConfig, RgbaColor, ThemeId, ThemePalette};
pub use topology::{EdgeKind, NodeKind, TopologyEdge, TopologyGraph, TopologyNode};
