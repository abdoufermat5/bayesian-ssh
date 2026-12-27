//! Local cache for GitHub release checks (24-hour TTL, atomic 0600 writes).

use super::github::{ReleaseInfo, UpdateChannel};
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Default freshness window for cached update checks (24 hours).
pub const UPDATE_CHECK_TTL_SECS: i64 = 86_400;

/// Environment variable that disables automatic/background update checks.
pub const NO_UPDATE_CHECK_ENV: &str = "BSSH_NO_UPDATE_CHECK";

/// Return `true` if `BSSH_NO_UPDATE_CHECK` is set to a truthy value.
pub fn update_check_disabled_by_env() -> bool {
    std::env::var(NO_UPDATE_CHECK_ENV).is_ok_and(|raw| {
        matches!(
            raw.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes"
        )
    })
}

/// Cached result of the most recent GitHub Releases check.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateCache {
    pub checked_at: DateTime<Utc>,
    pub channel: UpdateChannel,
    pub release: ReleaseInfo,
}

impl UpdateCache {
    /// Return `true` when this cache entry matches `channel` and is within TTL.
    pub fn is_fresh(&self, channel: UpdateChannel, now: DateTime<Utc>) -> bool {
        if self.channel != channel {
            return false;
        }
        let age = (now - self.checked_at).num_seconds();
        (0..UPDATE_CHECK_TTL_SECS).contains(&age)
    }
}

/// Default path: `<config_dir>/bayesian-ssh/update-check.json`.
pub fn default_cache_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from(".config"))
        .join("bayesian-ssh")
        .join("update-check.json")
}

/// Load a cached update check from `path`, returning `None` if missing or invalid.
pub fn load_cache(path: &Path) -> Option<UpdateCache> {
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

/// Atomically persist `cache` to `path` using a same-directory temp file (`0600`).
pub fn save_cache(path: &Path, cache: &UpdateCache) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)
        .with_context(|| format!("failed to create cache directory '{}'", parent.display()))?;

    let payload =
        serde_json::to_string_pretty(cache).context("failed to serialize update cache")?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)
        .context("failed to create temp file for update cache")?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tmp.as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o600))
            .context("failed to set 0600 permissions on update cache temp file")?;
    }

    tmp.write_all(payload.as_bytes())
        .context("failed to write update cache")?;
    tmp.flush().context("failed to flush update cache")?;
    tmp.as_file().sync_all().ok();
    tmp.persist(path)
        .map_err(|e| anyhow::anyhow!("failed to persist update cache: {}", e.error))?;
    Ok(())
}

/// Remove the cached update file if present.
pub fn clear_cache(path: &Path) {
    let _ = std::fs::remove_file(path);
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    fn sample_cache(channel: UpdateChannel, checked_at: DateTime<Utc>) -> UpdateCache {
        UpdateCache {
            checked_at,
            channel,
            release: ReleaseInfo {
                tag_name: "v3.1.0".into(),
                version: "3.1.0".into(),
                prerelease: channel == UpdateChannel::Prerelease,
                html_url: "https://example.com/v3.1.0".into(),
                published_at: None,
                body: "changelog".into(),
                assets: Vec::new(),
            },
        }
    }

    #[test]
    fn round_trips_cache_with_0600_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/update-check.json");
        let now = Utc::now();
        let cache = sample_cache(UpdateChannel::Stable, now);
        save_cache(&path, &cache).unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let loaded = load_cache(&path).unwrap();
        assert_eq!(loaded.release.tag_name, "v3.1.0");
        assert!(loaded.is_fresh(UpdateChannel::Stable, now + Duration::hours(1)));

        clear_cache(&path);
        assert!(load_cache(&path).is_none());
    }

    #[test]
    fn freshness_respects_ttl_and_channel() {
        let now = Utc::now();
        let cache = sample_cache(UpdateChannel::Stable, now);
        assert!(cache.is_fresh(UpdateChannel::Stable, now));
        assert!(cache.is_fresh(
            UpdateChannel::Stable,
            now + Duration::seconds(UPDATE_CHECK_TTL_SECS - 1)
        ));
        assert!(!cache.is_fresh(
            UpdateChannel::Stable,
            now + Duration::seconds(UPDATE_CHECK_TTL_SECS)
        ));
        assert!(!cache.is_fresh(UpdateChannel::Prerelease, now));
        assert!(!cache.is_fresh(UpdateChannel::Stable, now - Duration::seconds(1)));
    }
}
