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
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_unix_0600_permissions() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("nested").join("gui-settings.json");

        let mut custom = PersistedGuiSettings {
            theme: ThemeId::NordicBrass,
            effects: GpuEffectsConfig {
                window_blur: true,
                aurora_opacity: 0.08,
                reduced_motion: true,
                font_size_px: 15.0,
                line_height: 1.5,
            },
            pqc_policy: PqcPolicySetting::Require,
            sidebar_open: false,
            mux_mode: DefaultMuxMode::BsshMux,
            dock_always_expanded: true,
            terminal: TerminalBehaviorConfig {
                scrollback_lines: 10_000,
                copy_on_select: true,
                confirm_multiline_paste: false,
                auto_record_sessions: true,
                confirm_destructive_actions: true,
                right_click_action: RightClickAction::SmartCopyOrPaste,
                middle_click_paste: false,
                smart_ctrl_c_v: true,
                clear_selection_on_copy: true,
                trim_trailing_newline_on_paste: true,
                osc52_policy: Osc52Policy::Prompt,
                scroll_to_bottom_on_input: false,
                visual_bell: false,
                font_family: "Fira Code".to_string(),
                cursor_style: CursorStyleSetting::Beam,
                cursor_blink: false,
            },
            auto_check_updates: false,
            update_channel: UpdateChannelSetting::Prerelease,
            dismissed_update_version: Some("3.1.0-rc.1".into()),
            ..PersistedGuiSettings::default()
        };
        custom.apply_preset(WorkspacePreset::MinimalSsh);

        save_to(&path, &custom).expect("save ok");
        let loaded = load_from(&path).expect("load ok");
        assert_eq!(loaded, custom);

        #[cfg(unix)]
        {
            let mode = fs::metadata(&path).expect("metadata").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "expected 0600 permissions, got {mode:o}");
        }
    }

    #[test]
    fn missing_and_corrupt_files_fall_back_to_defaults() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing = dir.path().join("does-not-exist.json");
        assert!(load_from(&missing).is_err());
        let fallback_missing = load_or_default(&missing);
        assert_eq!(fallback_missing, PersistedGuiSettings::default());
        assert!(fallback_missing.sidebar_open);
        assert!(!fallback_missing.dock_always_expanded);

        let corrupt = dir.path().join("corrupt.json");
        fs::write(&corrupt, "{ not valid json").expect("write corrupt");
        assert!(load_from(&corrupt).is_err());
        let fallback_corrupt = load_or_default(&corrupt);
        assert_eq!(fallback_corrupt, PersistedGuiSettings::default());
    }

    #[test]
    fn legacy_json_deserializes_with_new_defaults() {
        let legacy = r#"{
            "theme": "NordicBrass",
            "pqc_policy": "Require",
            "sidebar_open": false,
            "mux_mode": "Tmux"
        }"#;
        let parsed: PersistedGuiSettings =
            serde_json::from_str(legacy).expect("legacy JSON should deserialize");
        assert_eq!(parsed.theme, ThemeId::NordicBrass);
        assert_eq!(parsed.pqc_policy, PqcPolicySetting::Require);
        assert!(!parsed.sidebar_open);
        assert_eq!(parsed.mux_mode, DefaultMuxMode::Tmux);
        assert_eq!(parsed.modules, EnabledModules::default());
        assert_eq!(parsed.dock_items, modules::default_operator_dock_items());
        assert!(!parsed.dock_always_expanded);
        assert_eq!(parsed.terminal, TerminalBehaviorConfig::default());
        assert!(parsed.auto_check_updates);
        assert_eq!(parsed.update_channel, UpdateChannelSetting::Stable);
        assert_eq!(parsed.dismissed_update_version, None);
    }

    #[test]
    fn update_channel_setting_metadata() {
        use bayesian_ssh::services::update::UpdateChannel;
        assert_eq!(
            UpdateChannelSetting::ALL,
            [
                UpdateChannelSetting::Stable,
                UpdateChannelSetting::Prerelease
            ]
        );
        assert_eq!(UpdateChannelSetting::Stable.label(), "Stable");
        assert_eq!(UpdateChannelSetting::Prerelease.label(), "Pre-release");
        assert_eq!(
            UpdateChannelSetting::Stable.to_update_channel(),
            UpdateChannel::Stable
        );
        assert_eq!(
            UpdateChannelSetting::Prerelease.to_update_channel(),
            UpdateChannel::Prerelease
        );
    }

    #[test]
    fn presets_configure_modules_and_dock_items() {
        let mut settings = PersistedGuiSettings::default();

        settings.apply_preset(WorkspacePreset::MinimalSsh);
        assert!(settings.modules.files);
        assert!(settings.modules.tunnels);
        assert!(settings.modules.snippets);
        assert!(settings.modules.credentials_vault);
        assert!(!settings.modules.pair_ops);
        assert!(!settings.modules.ai_jail);
        assert!(!settings.modules.trust);
        assert!(!settings.modules.teams);
        assert!(!settings.modules.replay);
        assert!(!settings.modules.kerberos);
        assert!(!settings.modules.cloud_sources);
        assert_eq!(
            settings.dock_items,
            vec![
                DockItemId::Canvas,
                DockItemId::Fleet,
                DockItemId::Files,
                DockItemId::Tunnels,
                DockItemId::Snippets,
            ]
        );

        settings.apply_preset(WorkspacePreset::Operator);
        assert_eq!(settings.modules, EnabledModules::default());
        assert_eq!(settings.dock_items.len(), 8);

        settings.apply_preset(WorkspacePreset::FullEnterprise);
        assert_eq!(settings.modules, EnabledModules::default());
        assert_eq!(settings.dock_items.len(), 10);
        assert!(settings.is_pinned_in_dock(DockItemId::Focus));
        assert!(settings.is_pinned_in_dock(DockItemId::PairOps));
    }

    #[test]
    fn dock_filtering_deduplication_toggling_and_reordering() {
        let mut settings = PersistedGuiSettings::default();
        settings.modules.ai_jail = false;
        settings.dock_items = vec![
            DockItemId::Canvas,
            DockItemId::AiJail,
            DockItemId::Canvas,
            DockItemId::Files,
        ];
        assert_eq!(
            settings.effective_dock_items(),
            vec![DockItemId::Canvas, DockItemId::Files]
        );

        // Fallback when all pinned items are disabled.
        settings.modules.files = false;
        settings.dock_items = vec![DockItemId::Files, DockItemId::AiJail];
        assert_eq!(
            settings.effective_dock_items(),
            vec![DockItemId::Canvas, DockItemId::Fleet]
        );

        // Reordering and boundary clamping.
        settings.dock_items = vec![DockItemId::Canvas, DockItemId::Fleet, DockItemId::Settings];
        settings.move_dock_item(DockItemId::Fleet, -1);
        assert_eq!(
            settings.dock_items,
            vec![DockItemId::Fleet, DockItemId::Canvas, DockItemId::Settings]
        );
        settings.move_dock_item(DockItemId::Fleet, -1);
        assert_eq!(settings.dock_items[0], DockItemId::Fleet);
        settings.move_dock_item(DockItemId::Canvas, 1);
        assert_eq!(
            settings.dock_items,
            vec![DockItemId::Fleet, DockItemId::Settings, DockItemId::Canvas]
        );

        // Toggling preserves the last remaining item.
        settings.dock_items = vec![DockItemId::Canvas, DockItemId::Fleet];
        settings.toggle_dock_item(DockItemId::Fleet);
        assert_eq!(settings.dock_items, vec![DockItemId::Canvas]);
        settings.toggle_dock_item(DockItemId::Canvas);
        assert_eq!(settings.dock_items, vec![DockItemId::Canvas]);
        settings.toggle_dock_item(DockItemId::Trust);
        assert_eq!(
            settings.dock_items,
            vec![DockItemId::Canvas, DockItemId::Trust]
        );
    }

    #[test]
    fn mux_mode_metadata() {
        assert_eq!(DefaultMuxMode::ALL.len(), 3);
        assert_eq!(DefaultMuxMode::None.as_str(), "none");
        assert_eq!(DefaultMuxMode::Tmux.label(), "tmux");
        assert_eq!(DefaultMuxMode::BsshMux.as_str(), "bssh-mux");
    }
}
