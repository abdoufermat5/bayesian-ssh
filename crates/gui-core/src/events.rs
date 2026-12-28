use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use uuid::Uuid;

use crate::osc::CommandBlock;
use crate::theme::ThemeId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum WorkspaceMode {
    #[default]
    Canvas,
    Focus,
    Fleet,
    Files,
    AiJail,
    Trust,
    Replay,
    Scheduler,
    Settings,
}

impl WorkspaceMode {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Canvas => "Canvas",
            Self::Focus => "Focus",
            Self::Fleet => "Fleet",
            Self::Files => "Files",
            Self::AiJail => "AI Jail",
            Self::Trust => "Trust",
            Self::Replay => "Replay",
            Self::Scheduler => "Scheduler",
            Self::Settings => "Settings",
        }
    }

    pub fn shortcut(&self) -> &'static str {
        match self {
            Self::Canvas => "1",
            Self::Focus => "2",
            Self::Fleet => "3",
            Self::Files => "4",
            Self::AiJail => "5",
            Self::Trust => "6",
            Self::Replay => "7",
            Self::Scheduler => "8",
            Self::Settings => ",",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum OverlayKind {
    #[default]
    None,
    Spotlight,
    Tunnels,
    Snippets,
    PairOps,
    Shortcuts,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PqcBadge {
    PostQuantum {
        algorithm: String,
    },
    Classical {
        algorithm: String,
    },
    #[default]
    Unknown,
}

impl PqcBadge {
    pub fn short_tag(&self) -> &'static str {
        match self {
            Self::PostQuantum { .. } => "PQ",
            Self::Classical { .. } => "CL",
            Self::Unknown => "--",
        }
    }

    pub fn is_pq(&self) -> bool {
        matches!(self, Self::PostQuantum { .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToastLevel {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Debug, Clone)]
pub enum CoreEvent {
    ModeChanged(WorkspaceMode),
    SessionOutput {
        session_id: Uuid,
        bytes: Vec<u8>,
    },
    SessionExited {
        session_id: Uuid,
        exit_code: Option<i32>,
    },
    CommandFinished {
        session_id: Uuid,
        block: CommandBlock,
    },
    BroadcastDivergence {
        divergent_count: usize,
    },
    PairOpsUpdated,
    AiControlUpdated,
    SchedulerUpdated,
    ThemeChanged(ThemeId),
    Toast {
        level: ToastLevel,
        message: String,
    },
    /// Terminal emitted an OSC 52 clipboard write request.
    TerminalClipboardWrite {
        session_id: Uuid,
        text: String,
    },
    /// Terminal emitted an OSC 52 clipboard read request.
    TerminalClipboardReadRequest {
        session_id: Uuid,
    },
    /// Terminal updated its dynamic window/pane title via OSC 0/2.
    TerminalTitleChanged {
        session_id: Uuid,
        title: String,
    },
    /// Terminal received a BEL (`0x07`) control character.
    TerminalBell {
        session_id: Uuid,
    },
}

#[derive(Clone)]
pub struct EventBus {
    tx: broadcast::Sender<CoreEvent>,
}

impl EventBus {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(512);
        Self { tx }
    }

    pub fn emit(&self, event: CoreEvent) {
        let _ = self.tx.send(event);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<CoreEvent> {
        self.tx.subscribe()
    }
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}
