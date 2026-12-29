use serde::{Deserialize, Serialize};
use std::path::PathBuf;

mod load;
mod timezone;
mod validate;

pub use crate::services::update::UpdateConfig;
pub use timezone::{COMMON_TIMEZONES, DisplayTimezone, format_utc_offset};
pub use validate::{atomic_write, enforce_secure_dir, enforce_secure_file, ensure_secure_dir};

/// Maximum length of an environment name (it becomes a directory name).
const MAX_ENV_NAME_LEN: usize = 64;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AuthConfig {
    /// Override identity file paths (equivalent to `-i` flag). Empty = auto-discover.
    pub identity_files: Vec<PathBuf>,
    /// Prefer ssh-agent when available.
    pub use_agent: bool,
    /// Path to ssh-agent socket; `None` → read `SSH_AUTH_SOCK`.
    pub agent_socket: Option<PathBuf>,
}

impl Default for AuthConfig {
    fn default() -> Self {
        Self {
            identity_files: Vec::new(),
            use_agent: true,
            agent_socket: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TransportConfig {
    pub force_subprocess: bool,
    /// `strict` | `accept-new` | `off`; `yes`/`no` are accepted as aliases of
    /// `strict`/`off`. Parsed by [`HostKeyPolicy`], never matched as a raw string.
    pub strict_host_key_checking: String,
}

impl Default for TransportConfig {
    fn default() -> Self {
        Self {
            force_subprocess: false,
            strict_host_key_checking: HostKeyPolicy::AcceptNew.as_str().into(),
        }
    }
}

impl TransportConfig {
    /// The host-key policy this config asks for. An unrecognised value fails
    /// closed to [`HostKeyPolicy::Strict`] — never to `accept-new`.
    pub fn host_key_policy(&self) -> HostKeyPolicy {
        HostKeyPolicy::from_config(&self.strict_host_key_checking)
    }

    /// Replace an unrecognised policy with `strict` and return the offending
    /// value so the caller can warn. Recognised aliases (`yes`/`no`) are left
    /// alone: the value round-trips through serde untouched.
    fn sanitise_host_key_policy(&mut self) -> Option<String> {
        if HostKeyPolicy::parse(&self.strict_host_key_checking).is_some() {
            return None;
        }
        Some(std::mem::replace(
            &mut self.strict_host_key_checking,
            HostKeyPolicy::Strict.as_str().to_string(),
        ))
    }
}

/// Host-key verification policy (`transport.strict_host_key_checking`).
///
/// A single parse feeds both transports and the audit checks, so `yes`/`no`
/// (OpenSSH's own spelling) cannot mean different things on different paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostKeyPolicy {
    /// Refuse hosts that are unknown or whose key changed.
    Strict,
    /// Refuse a changed key; trust a first-seen host key and pin it (TOFU).
    AcceptNew,
    /// Accept any host key, including a changed one.
    Off,
}

impl HostKeyPolicy {
    /// Canonical config value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Strict => "strict",
            Self::AcceptNew => "accept-new",
            Self::Off => "off",
        }
    }

    /// Parse a configured value. Accepts the documented values plus the
    /// OpenSSH `yes`/`no` aliases, case-insensitively; `None` means the value
    /// is not a policy at all.
    pub fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "strict" | "yes" => Some(Self::Strict),
            "accept-new" => Some(Self::AcceptNew),
            "off" | "no" => Some(Self::Off),
            _ => None,
        }
    }

    /// Parse a configured value, failing closed to [`Self::Strict`].
    pub fn from_config(value: &str) -> Self {
        Self::parse(value).unwrap_or(Self::Strict)
    }
}

/// bssh AI settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AiConfig {
    /// Named agent policies; `default` is used when none is given.
    pub policies: std::collections::BTreeMap<String, crate::services::ai::types::Policy>,
    /// Record `run` output of agent calls as asciicast, like interactive sessions.
    pub record_output: bool,
    /// Approval requests with no answer expire as denied after this many seconds.
    pub approval_timeout_secs: u64,
    /// Inventory source names (`bssh source list`) whose host tags may relax the AI policy:
    /// scope by tag and `approval.in-client`. Tags on a connection added by hand are always
    /// trusted; tags from a Teams vault or a cloud inventory are not, because anyone who can
    /// edit that source can add or remove them. Every tag still counts toward
    /// `approval.two-person`, which can only make a decision stricter.
    pub trusted_tag_sources: Vec<String>,
    /// Optional local/BYOK LLM backend for terminal error diagnosis, command synthesis, and runbooks.
    /// Stores API keys strictly by environment variable name — never raw secrets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub llm_backend: Option<crate::services::ai::synthesis::LlmBackend>,
    /// Saved BYOK / local LLM provider profiles for instant switching.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub llm_profiles: Vec<crate::services::ai::synthesis::LlmProfile>,
    /// Active profile ID inside `llm_profiles`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_llm_profile_id: Option<String>,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            policies: Default::default(),
            record_output: true,
            approval_timeout_secs: 300,
            trusted_tag_sources: Vec::new(),
            llm_backend: None,
            llm_profiles: Vec::new(),
            active_llm_profile_id: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RecordingConfig {
    /// Master switch.
    pub enabled: bool,
    /// Record only connections carrying one of these tags; empty = all connections.
    pub tags: Vec<String>,
    /// Stop writing events once a recording reaches this size.
    pub max_bytes_per_session: u64,
    /// Recordings older than this are deleted (file, recording_path and text index). 0 = keep forever.
    pub retention_days: u32,
}

impl Default for RecordingConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            tags: Vec::new(),
            max_bytes_per_session: 50 * 1024 * 1024,
            retention_days: 90,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PredictionConfig {
    pub enabled: bool,
    pub capture_cwd: bool,
    pub window_days: u32,
}

impl Default for PredictionConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            capture_cwd: true,
            window_days: 180,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(skip, default = "default_environment")]
    pub environment: String,
    pub database_path: PathBuf,
    pub default_user: String,
    pub default_bastion: Option<String>,
    pub default_bastion_user: Option<String>,
    pub default_port: u16,
    pub use_kerberos_by_default: bool,
    pub ssh_config_path: Option<PathBuf>,
    pub log_level: String,
    /// Set once the pre-2.10.3 default `log_level = "info"` has been
    /// migrated to `"warn"`. After that, `"info"` is an explicit choice.
    #[serde(default)]
    pub log_level_migrated: bool,
    pub auto_save_history: bool,
    pub max_history_size: usize,
    #[serde(default = "default_search_mode")]
    pub search_mode: String, // "bayesian" or "fuzzy"
    #[serde(default)]
    pub transport: TransportConfig,
    #[serde(default)]
    pub auth: AuthConfig,
    #[serde(default)]
    pub recording: RecordingConfig,
    #[serde(default)]
    pub prediction: PredictionConfig,
    #[serde(default)]
    pub ai: AiConfig,
    #[serde(default)]
    pub updates: UpdateConfig,
    /// Global display timezone for human-facing timestamps (`"local"`, `"utc"`, IANA name, or `"±HH:MM"`).
    #[serde(default)]
    pub timezone: DisplayTimezone,
}

fn default_search_mode() -> String {
    "bayesian".to_string()
}

fn default_environment() -> String {
    "default".to_string()
}

impl Default for AppConfig {
    fn default() -> Self {
        Self::default_for_env("default")
    }
}

#[derive(Debug, Clone)]
pub struct AppConfigUpdates {
    pub default_user: Option<String>,
    pub default_bastion: Option<Option<String>>,
    pub default_bastion_user: Option<Option<String>>,
    pub default_port: Option<u16>,
    pub use_kerberos_by_default: Option<bool>,
    pub log_level: Option<String>,
    pub auto_save_history: Option<bool>,
    pub max_history_size: Option<usize>,
    pub search_mode: Option<String>,
    /// Host-key policy to store; the caller must have parsed the value, so an
    /// unknown setting is rejected before it can reach the config file.
    pub strict_host_key_checking: Option<HostKeyPolicy>,
    pub recording_enabled: Option<bool>,
    pub recording_tags: Option<Vec<String>>,
    pub prediction_enabled: Option<bool>,
    pub capture_cwd: Option<bool>,
    pub timezone: Option<DisplayTimezone>,
}

#[cfg(test)]
mod tests;
