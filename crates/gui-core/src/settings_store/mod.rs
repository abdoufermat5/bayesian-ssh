//! Atomic `0600` JSON persistence for Bayesian SSH v3 GUI settings.
//!
//! Stores user preferences at `<config_dir>/bayesian-ssh/gui-settings.json`
//! using a same-directory temporary file, `sync_all`, restrictive `0600`
//! permissions on Unix, and atomic rename.

mod modules;

use std::fs::{self, OpenOptions};
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use bayesian_ssh::config::DisplayTimezone;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::theme::{GpuEffectsConfig, ThemeId};
pub use modules::{
    CursorStyleSetting, DockItemId, EnabledModules, Osc52Policy, RightClickAction,
    TerminalBehaviorConfig, WorkspacePreset,
};

/// User-selectable post-quantum SSH KEX negotiation policy in GUI settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PqcPolicySetting {
    #[default]
    Prefer,
    Require,
    WarnClassical,
}

impl PqcPolicySetting {
    pub const ALL: [Self; 3] = [Self::Prefer, Self::Require, Self::WarnClassical];

    pub fn label(self) -> &'static str {
        match self {
            Self::Prefer => "Prefer PQ",
            Self::Require => "Require PQ",
            Self::WarnClassical => "Warn Classical",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Prefer => "prefer",
            Self::Require => "require",
            Self::WarnClassical => "warn-classical",
        }
    }
}

/// Default terminal multiplexer mode attached on new remote SSH sessions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DefaultMuxMode {
    #[default]
    None,
    Tmux,
    BsshMux,
}

impl DefaultMuxMode {
    pub const ALL: [Self; 3] = [Self::None, Self::Tmux, Self::BsshMux];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Tmux => "tmux",
            Self::BsshMux => "bssh-mux",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Tmux => "tmux",
            Self::BsshMux => "bssh-mux",
        }
    }
}

/// User-selectable release channel for desktop application updates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum UpdateChannelSetting {
    #[default]
    Stable,
    Prerelease,
}

impl UpdateChannelSetting {
    pub const ALL: [Self; 2] = [Self::Stable, Self::Prerelease];

    pub fn label(self) -> &'static str {
        match self {
            Self::Stable => "Stable",
            Self::Prerelease => "Pre-release",
        }
    }

    pub fn to_update_channel(self) -> bayesian_ssh::services::update::UpdateChannel {
        match self {
            Self::Stable => bayesian_ssh::services::update::UpdateChannel::Stable,
            Self::Prerelease => bayesian_ssh::services::update::UpdateChannel::Prerelease,
        }
    }
}

fn default_true() -> bool {
    true
}

/// Persisted GUI preferences stored in `gui-settings.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedGuiSettings {
    pub theme: ThemeId,
    pub effects: GpuEffectsConfig,
    pub pqc_policy: PqcPolicySetting,
    pub sidebar_open: bool,
    pub mux_mode: DefaultMuxMode,
    pub modules: EnabledModules,
    pub dock_items: Vec<DockItemId>,
    pub dock_always_expanded: bool,
    pub terminal: TerminalBehaviorConfig,
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    #[serde(default)]
    pub update_channel: UpdateChannelSetting,
    #[serde(default)]
    pub dismissed_update_version: Option<String>,
    /// Global display timezone for human-facing timestamps (`"local"`, `"utc"`, IANA name, or `"±HH:MM"`).
    #[serde(default)]
    pub timezone: DisplayTimezone,
    /// Keep the app running in the system tray when closing the main window.
    #[serde(default = "default_true")]
    pub close_to_tray: bool,
}

impl Default for PersistedGuiSettings {
    fn default() -> Self {
        Self {
            theme: ThemeId::default(),
            effects: GpuEffectsConfig::default(),
            pqc_policy: PqcPolicySetting::default(),
            sidebar_open: true,
            mux_mode: DefaultMuxMode::default(),
            modules: EnabledModules::default(),
            dock_items: modules::default_operator_dock_items(),
            dock_always_expanded: false,
            terminal: TerminalBehaviorConfig::default(),
            auto_check_updates: true,
            update_channel: UpdateChannelSetting::default(),
            dismissed_update_version: None,
            timezone: DisplayTimezone::default(),
            close_to_tray: true,
        }
    }
}

impl PersistedGuiSettings {
    /// Returns enabled, deduplicated pinned dock items, falling back to
    /// `[Canvas, Fleet]` if filtering leaves the dock empty.
    pub fn effective_dock_items(&self) -> Vec<DockItemId> {
        let mut out = Vec::with_capacity(self.dock_items.len());
        for &item in &self.dock_items {
            if self.modules.is_dock_item_enabled(item) && !out.contains(&item) {
                out.push(item);
            }
        }
        if out.is_empty() {
            return vec![DockItemId::Canvas, DockItemId::Fleet];
        }
        out
    }

    pub fn is_pinned_in_dock(&self, item: DockItemId) -> bool {
        self.dock_items.contains(&item)
    }

    /// Toggles whether `item` is pinned in the dock.
    ///
    /// Never allows removing the last remaining item, and preserves `Canvas`
    /// if the list would otherwise become empty.
    pub fn toggle_dock_item(&mut self, item: DockItemId) {
        if self.dock_items.contains(&item) {
            if !self.dock_items.iter().any(|&other| other != item) {
                if self.dock_items.is_empty() {
                    self.dock_items.push(DockItemId::Canvas);
                }
                return;
            }
            self.dock_items.retain(|&existing| existing != item);
        } else {
            self.dock_items.push(item);
        }
        if self.dock_items.is_empty() {
            self.dock_items.push(DockItemId::Canvas);
        }
    }

    /// Reorders a pinned dock item left (`delta < 0`) or right (`delta > 0`).
    pub fn move_dock_item(&mut self, item: DockItemId, delta: isize) {
        if delta == 0 || self.dock_items.len() < 2 {
            return;
        }
        let Some(pos) = self
            .dock_items
            .iter()
            .position(|&existing| existing == item)
        else {
            return;
        };
        let max_idx = (self.dock_items.len() - 1) as isize;
        let target = (pos as isize).saturating_add(delta).clamp(0, max_idx) as usize;
        if target == pos {
            return;
        }
        let moved = self.dock_items.remove(pos);
        self.dock_items.insert(target, moved);
    }

    /// Applies one of the built-in workspace presets to module flags and dock pins.
    pub fn apply_preset(&mut self, preset: WorkspacePreset) {
        match preset {
            WorkspacePreset::MinimalSsh => {
                self.modules = EnabledModules {
                    files: true,
                    tunnels: true,
                    snippets: true,
                    pair_ops: false,
                    ai_jail: false,
                    trust: false,
                    teams: false,
                    replay: false,
                    scheduler: false,
                    credentials_vault: true,
                    kerberos: false,
                    cloud_sources: false,
                };
                self.dock_items = vec![
                    DockItemId::Canvas,
                    DockItemId::Fleet,
                    DockItemId::Files,
                    DockItemId::Tunnels,
                    DockItemId::Snippets,
                ];
            }
            WorkspacePreset::Operator => {
                self.modules = EnabledModules::default();
                self.dock_items = modules::default_operator_dock_items();
            }
            WorkspacePreset::FullEnterprise => {
                self.modules = EnabledModules::default();
                self.dock_items = vec![
                    DockItemId::Canvas,
                    DockItemId::Focus,
                    DockItemId::Fleet,
                    DockItemId::Files,
                    DockItemId::Tunnels,
                    DockItemId::Snippets,
                    DockItemId::PairOps,
                    DockItemId::AiJail,
                    DockItemId::Trust,
                    DockItemId::Replay,
                    DockItemId::Scheduler,
                ];
            }
        }
    }
}

/// Canonical path to the persisted GUI settings JSON file.
pub fn settings_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("bayesian-ssh")
        .join("gui-settings.json")
}

/// Loads persisted settings from [`settings_path`], returning defaults on
/// missing or corrupt files (logging a warning on parse/read errors).
pub fn load() -> PersistedGuiSettings {
    load_or_default(&settings_path())
}

fn load_or_default(path: &Path) -> PersistedGuiSettings {
    match load_from(path) {
        Ok(settings) => settings,
        Err(err) => {
            if path.exists() {
                tracing::warn!(
                    path = %path.display(),
                    error = %err,
                    "failed to load GUI settings; falling back to defaults"
                );
            }
            PersistedGuiSettings::default()
        }
    }
}

/// Loads and deserializes GUI settings from an explicit path.
pub fn load_from(path: &Path) -> Result<PersistedGuiSettings> {
    let raw = fs::read_to_string(path)
        .with_context(|| format!("failed to read GUI settings from {}", path.display()))?;
    serde_json::from_str(&raw)
        .with_context(|| format!("failed to parse GUI settings JSON in {}", path.display()))
}

/// Atomically persists `settings` to [`settings_path`] with `0600` permissions on Unix.
pub fn save(settings: &PersistedGuiSettings) -> Result<()> {
    save_to(&settings_path(), settings)
}

/// Atomically writes `settings` to `path` via a same-directory temporary file
/// with `0600` mode (Unix), `sync_all`, and atomic rename.
pub fn save_to(path: &Path, settings: &PersistedGuiSettings) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)
        .with_context(|| format!("failed to create settings directory {}", parent.display()))?;

    let payload =
        serde_json::to_vec_pretty(settings).context("failed to serialize GUI settings")?;
    let tmp_name = format!(
        ".gui-settings.{}.{}.tmp",
        std::process::id(),
        Uuid::new_v4().simple()
    );
    let tmp_path = parent.join(tmp_name);

    let write_result = (|| -> Result<()> {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        opts.mode(0o600);

        let mut file = opts
            .open(&tmp_path)
            .with_context(|| format!("failed to create temp file {}", tmp_path.display()))?;

        #[cfg(unix)]
        fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600))
            .with_context(|| format!("failed to chmod 0600 on {}", tmp_path.display()))?;

        file.write_all(&payload)
            .with_context(|| format!("failed to write temp settings {}", tmp_path.display()))?;
        file.sync_all()
            .with_context(|| format!("failed to sync temp settings {}", tmp_path.display()))?;
        drop(file);

        fs::rename(&tmp_path, path).with_context(|| {
            format!(
                "failed to atomically rename {} to {}",
                tmp_path.display(),
                path.display()
            )
        })?;
        Ok(())
    })();

    if write_result.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    write_result
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod close_to_tray_tests {
    use super::*;

    #[test]
    fn close_to_tray_defaults_true_when_missing_from_json() {
        let parsed: PersistedGuiSettings =
            serde_json::from_str(r#"{"sidebar_open": false}"#).expect("deserialize");
        assert!(parsed.close_to_tray);
        assert!(PersistedGuiSettings::default().close_to_tray);

        let explicit_false: PersistedGuiSettings =
            serde_json::from_str(r#"{"close_to_tray": false}"#).expect("deserialize");
        assert!(!explicit_false.close_to_tray);
    }
}
