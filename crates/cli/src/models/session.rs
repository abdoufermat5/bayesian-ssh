use crate::models::Connection;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub id: Uuid,
    pub connection: Connection,
    #[serde(default)]
    pub transport: Option<String>,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    pub status: SessionStatus,
    pub pid: Option<u32>,
    pub exit_code: Option<i32>,
    /// Asciicast v2 file holding the recorded output, when recording is on.
    #[serde(default)]
    pub recording_path: Option<String>,
    /// Where and when the session was started, used for predictive ranking.
    #[serde(default)]
    pub context: SessionContext,
}

/// Launch context captured at connect time. Every field is optional: the
/// desktop app has no working directory, and old rows predate the columns.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SessionContext {
    /// Working directory the CLI was invoked from.
    pub cwd: Option<String>,
    /// Top-level directory of the git repository containing `cwd`.
    pub git_root: Option<String>,
    /// Active git branch name when `git_root` is present.
    #[serde(default)]
    pub git_branch: Option<String>,
    /// Connection of the previous session started within the lookback window.
    pub prev_connection_id: Option<Uuid>,
    /// Local hour of day (0-23) at session start.
    pub local_hour: Option<u8>,
    /// Local weekday at session start, Monday = 0.
    pub local_weekday: Option<u8>,
    /// Compact local network/VPN/realm fingerprint (no network I/O).
    #[serde(default)]
    pub network_context: Option<String>,
}

/// Stable, lower-case discriminator stored in the `sessions.status_kind`
/// column. Used for indexed queries (e.g. "active sessions", "failed
/// sessions") without parsing the JSON `status` blob.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SessionStatusKind {
    Starting,
    Active,
    Disconnected,
    Terminated,
    Error,
}

impl SessionStatusKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SessionStatusKind::Starting => "starting",
            SessionStatusKind::Active => "active",
            SessionStatusKind::Disconnected => "disconnected",
            SessionStatusKind::Terminated => "terminated",
            SessionStatusKind::Error => "error",
        }
    }
}

impl std::str::FromStr for SessionStatusKind {
    type Err = std::convert::Infallible;
    /// Parse a `status_kind` string back into the enum. Unknown values
    /// map to `SessionStatusKind::Error` for forward-compatibility.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "starting" => Ok(SessionStatusKind::Starting),
            "active" => Ok(SessionStatusKind::Active),
            "disconnected" => Ok(SessionStatusKind::Disconnected),
            "terminated" => Ok(SessionStatusKind::Terminated),
            _ => Ok(SessionStatusKind::Error),
        }
    }
}

impl Session {
    /// What the session connected to, as `user@host:port`. Stored with the
    /// session so the history stays readable for direct connections and
    /// after the host is edited or removed.
    pub fn target(&self) -> String {
        format!(
            "{}@{}:{}",
            self.connection.user, self.connection.host, self.connection.port
        )
    }
}

impl SessionStatus {
    pub fn kind(&self) -> SessionStatusKind {
        match self {
            SessionStatus::Starting => SessionStatusKind::Starting,
            SessionStatus::Active => SessionStatusKind::Active,
            SessionStatus::Disconnected => SessionStatusKind::Disconnected,
            SessionStatus::Terminated => SessionStatusKind::Terminated,
            SessionStatus::Error(_) => SessionStatusKind::Error,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum SessionStatus {
    Starting,
    Active,
    Disconnected,
    Terminated,
    Error(String),
}

impl Session {
    pub fn new(connection: Connection) -> Self {
        Self {
            id: Uuid::new_v4(),
            connection,
            transport: None,
            started_at: Utc::now(),
            ended_at: None,
            status: SessionStatus::Starting,
            pid: None,
            exit_code: None,
            recording_path: None,
            context: SessionContext::default(),
        }
    }

    pub fn mark_active(&mut self, pid: u32) {
        self.status = SessionStatus::Active;
        self.pid = Some(pid);
    }

    pub fn mark_disconnected(&mut self) {
        self.status = SessionStatus::Disconnected;
        self.ended_at = Some(Utc::now());
    }

    pub fn mark_terminated(&mut self, exit_code: i32) {
        self.status = SessionStatus::Terminated;
        self.ended_at = Some(Utc::now());
        self.exit_code = Some(exit_code);
    }

    pub fn mark_error(&mut self, error: String) {
        self.status = SessionStatus::Error(error);
        self.ended_at = Some(Utc::now());
    }

    pub fn is_active(&self) -> bool {
        matches!(self.status, SessionStatus::Active)
    }

    pub fn duration(&self) -> Option<chrono::Duration> {
        self.ended_at
            .or_else(|| Some(Utc::now()))
            .map(|end| end - self.started_at)
    }
}

/// Session history entry for display purposes
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionHistoryEntry {
    #[serde(default)]
    pub session_id: String,
    pub connection_name: String,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    pub status: SessionStatus,
    pub exit_code: Option<i32>,
    pub duration: Option<chrono::Duration>,
    #[serde(default)]
    pub recording_path: Option<String>,
}

/// Full-text search hit across recorded session output.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionTextHit {
    pub session_id: String,
    pub connection_name: String,
    pub started_at: DateTime<Utc>,
    pub snippet: String,
}
