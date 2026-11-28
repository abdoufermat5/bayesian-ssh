use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Port-forwarding direction for a saved or active tunnel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TunnelKind {
    /// Local forward (`-L [bind_host:]bind_port:remote_host:remote_port`).
    Local,
    /// Remote forward (`-R [bind_host:]bind_port:remote_host:remote_port`).
    Remote,
    /// Dynamic SOCKS5 proxy (`-D [bind_host:]bind_port`).
    Dynamic,
}

impl TunnelKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Remote => "remote",
            Self::Dynamic => "dynamic",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "local" | "l" => Some(Self::Local),
            "remote" | "r" => Some(Self::Remote),
            "dynamic" | "d" | "socks" | "socks5" => Some(Self::Dynamic),
            _ => None,
        }
    }
}

impl std::fmt::Display for TunnelKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Persistent named SSH tunnel profile linked to a saved `Connection`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tunnel {
    pub id: Uuid,
    pub name: String,
    pub connection_id: Uuid,
    pub kind: TunnelKind,
    pub bind_host: String,
    pub bind_port: u16,
    /// Target host (`-L` remote destination or `-R` local destination). `None` for `Dynamic`.
    pub remote_host: Option<String>,
    /// Target port (`-L` remote destination or `-R` local destination). `None` for `Dynamic`.
    pub remote_port: Option<u16>,
    pub auto_reconnect: bool,
    pub description: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Tunnel {
    #[expect(clippy::too_many_arguments, reason = "explicit domain constructor")]
    pub fn new(
        name: String,
        connection_id: Uuid,
        kind: TunnelKind,
        bind_host: String,
        bind_port: u16,
        remote_host: Option<String>,
        remote_port: Option<u16>,
        auto_reconnect: bool,
        description: Option<String>,
    ) -> Self {
        let now = Utc::now();
        Self {
            id: Uuid::new_v4(),
            name,
            connection_id,
            kind,
            bind_host,
            bind_port,
            remote_host,
            remote_port,
            auto_reconnect,
            description,
            created_at: now,
            updated_at: now,
        }
    }

    /// True when `bind_host` exposes the tunnel beyond loopback.
    pub fn is_non_loopback(&self) -> bool {
        let h = self.bind_host.trim().trim_matches(['[', ']']);
        !matches!(h, "127.0.0.1" | "::1" | "localhost")
    }

    /// True when activating this tunnel should present a network-exposure warning.
    pub fn requires_exposure_warning(&self) -> bool {
        self.kind == TunnelKind::Remote || self.is_non_loopback()
    }
}

/// Live runtime state of a supervised tunnel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum TunnelRuntimeState {
    Stopped,
    Starting,
    Active {
        since: DateTime<Utc>,
        active_conns: u32,
    },
    Reconnecting {
        attempt: u32,
        next_retry_ms: u64,
        last_error: String,
    },
    Failed {
        reason: String,
        permanent: bool,
    },
}
