//! Atomic `0600` JSON persistence for Bayesian SSH v3 GUI settings.
//!
//! Stores user preferences at `<config_dir>/bayesian-ssh/gui-settings.json`
//! using a same-directory temporary file, `sync_all`, restrictive `0600`
//! permissions on Unix, and atomic rename.

use std::fs::{self, OpenOptions};
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::theme::{GpuEffectsConfig, ThemeId};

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

/// Persisted GUI preferences stored in `gui-settings.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedGuiSettings {
    pub theme: ThemeId,
    pub effects: GpuEffectsConfig,
    pub pqc_policy: PqcPolicySetting,
    pub sidebar_open: bool,
    pub mux_mode: DefaultMuxMode,
}

impl Default for PersistedGuiSettings {
    fn default() -> Self {
        Self {
            theme: ThemeId::default(),
            effects: GpuEffectsConfig::default(),
            pqc_policy: PqcPolicySetting::default(),
            sidebar_open: true,
            mux_mode: DefaultMuxMode::default(),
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

        let custom = PersistedGuiSettings {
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
        };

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

        let corrupt = dir.path().join("corrupt.json");
        fs::write(&corrupt, "{ not valid json").expect("write corrupt");
        assert!(load_from(&corrupt).is_err());
        let fallback_corrupt = load_or_default(&corrupt);
        assert_eq!(fallback_corrupt, PersistedGuiSettings::default());
    }

    #[test]
    fn mux_mode_metadata() {
        assert_eq!(DefaultMuxMode::ALL.len(), 3);
        assert_eq!(DefaultMuxMode::None.as_str(), "none");
        assert_eq!(DefaultMuxMode::Tmux.label(), "tmux");
        assert_eq!(DefaultMuxMode::BsshMux.as_str(), "bssh-mux");
    }
}
