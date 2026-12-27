//! Self-update checking, verification, installation, and application metadata.

pub mod apply;
pub mod cache;
pub mod detect;
pub mod github;
pub mod semver;
pub mod verify;

pub use apply::{ApplyOptions, ApplyOutcome, ElevationMode, UpdateProgress, apply_release};
pub use cache::{
    NO_UPDATE_CHECK_ENV, UPDATE_CHECK_TTL_SECS, UpdateCache, clear_cache, default_cache_path,
    load_cache, save_cache, update_check_disabled_by_env,
};
pub use detect::{InstallMethod, detect_install_method, detect_install_method_for};
pub use github::{
    GITHUB_REPO, ReleaseAsset, ReleaseInfo, UpdateChannel, build_github_client, deb_arch,
    deb_asset_name, fetch_latest_release, fetch_release_by_tag, rpm_asset_name,
    standalone_asset_name, target_os_arch,
};
pub use semver::{PreIdent, SemVer, is_newer, is_valid_release_tag};
pub use verify::{
    COSIGN_IDENTITY_REGEXP, COSIGN_OIDC_ISSUER, CosignStatus, VerificationReport,
    is_cosign_available, parse_sha256sums, sha256_file_hex, verify_cosign_bundle,
    verify_file_checksum,
};

use anyhow::{Context, Result, anyhow};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::process::{Command, Stdio};

/// Update-checking configuration persisted inside `AppConfig`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateConfig {
    pub auto_check: bool,
    /// `"stable"` (default) or `"prerelease"`.
    pub channel: String,
}

impl Default for UpdateConfig {
    fn default() -> Self {
        Self {
            auto_check: true,
            channel: "stable".into(),
        }
    }
}

/// Static application identity and links shown in CLI info and desktop About UI.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct AppInfo {
    pub name: &'static str,
    pub binary: &'static str,
    pub tagline: &'static str,
    pub version: &'static str,
    pub os: &'static str,
    pub arch: &'static str,
    pub maintainer: &'static str,
    pub maintainer_url: &'static str,
    pub website_url: &'static str,
    pub repository_url: &'static str,
    pub docs_url: &'static str,
    pub issues_url: &'static str,
    pub license: &'static str,
}

/// Canonical [`AppInfo`] for this build of Bayesian SSH.
pub const APP_INFO: AppInfo = AppInfo {
    name: "Bayesian SSH",
    binary: "bayesian-ssh",
    tagline: "A fast and lightweight SSH session manager with Kerberos support",
    version: env!("CARGO_PKG_VERSION"),
    os: std::env::consts::OS,
    arch: std::env::consts::ARCH,
    maintainer: "Abdoufermat5",
    maintainer_url: "https://github.com/abdoufermat5",
    website_url: "https://abdoufermat.dev/",
    repository_url: "https://github.com/abdoufermat5/bayesian-ssh",
    docs_url: "https://bssh.abdoufermat.dev",
    issues_url: "https://github.com/abdoufermat5/bayesian-ssh/issues",
    license: "MIT",
};

/// Result of a synchronous or cached update check.
#[derive(Debug, Clone, Serialize)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub channel: UpdateChannel,
    pub install_method: InstallMethod,
    pub latest: ReleaseInfo,
    pub update_available: bool,
    pub from_cache: bool,
    pub checked_at: DateTime<Utc>,
}

/// Check for updates synchronously, reading from the local 24h cache unless
/// `force_network` is true. Safe to call inside or outside a Tokio runtime.
pub fn check_for_update_sync(
    channel: UpdateChannel,
    force_network: bool,
) -> Result<UpdateCheckResult> {
    let cache_path = default_cache_path();
    let now = Utc::now();
    let current_version = env!("CARGO_PKG_VERSION").to_string();
    let install_method = detect_install_method();

    if !force_network
        && let Some(cached) = load_cache(&cache_path)
        && cached.is_fresh(channel, now)
    {
        let update_available = is_newer(&cached.release.tag_name, &current_version);
        return Ok(UpdateCheckResult {
            current_version,
            channel,
            install_method,
            latest: cached.release,
            update_available,
            from_cache: true,
            checked_at: cached.checked_at,
        });
    }

    let latest = block_on_sync(fetch_latest_release(channel))?;
    let checked_at = Utc::now();
    let entry = UpdateCache {
        checked_at,
        channel,
        release: latest.clone(),
    };
    if let Err(err) = save_cache(&cache_path, &entry) {
        tracing::debug!("failed to save update check cache: {err}");
    }
    let update_available = is_newer(&latest.tag_name, &current_version);
    Ok(UpdateCheckResult {
        current_version,
        channel,
        install_method,
        latest,
        update_available,
        from_cache: false,
        checked_at,
    })
}

/// Fast (<1 ms), network-free lookup of the local update cache.
/// Returns `Some((current, latest, is_stale))` when cached for `channel`, or `None`.
pub fn cached_update_hint(channel: UpdateChannel) -> Option<(String, String, bool)> {
    let cached = load_cache(&default_cache_path())?;
    if cached.channel != channel {
        return None;
    }
    let is_stale = !cached.is_fresh(channel, Utc::now());
    Some((
        env!("CARGO_PKG_VERSION").to_string(),
        cached.release.version,
        is_stale,
    ))
}

/// Spawn a detached background process running `bayesian-ssh update --check-background`.
pub fn spawn_background_cache_refresh() {
    if update_check_disabled_by_env() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let _ = Command::new(exe)
        .args(["update", "--check-background"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// Apply a release synchronously from CLI or GUI threads. Safe to call whether
/// or not a Tokio runtime is active on the current thread.
pub fn perform_update_sync(
    release: &ReleaseInfo,
    method: &InstallMethod,
    opts: &ApplyOptions,
    on_progress: &(dyn Fn(UpdateProgress) + Send + Sync),
) -> Result<ApplyOutcome> {
    let run = || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .context("failed to create tokio runtime for update install")?;
        rt.block_on(apply_release(release, method, opts, on_progress))
    };
    if tokio::runtime::Handle::try_current().is_ok() {
        std::thread::scope(|s| {
            s.spawn(run)
                .join()
                .map_err(|_| anyhow!("update worker thread panicked"))?
        })
    } else {
        run()
    }
}

fn block_on_sync<F, T>(fut: F) -> Result<T>
where
    F: std::future::Future<Output = Result<T>> + Send + 'static,
    T: Send + 'static,
{
    let run = move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .context("failed to create tokio runtime for update check")?;
        rt.block_on(fut)
    };
    if tokio::runtime::Handle::try_current().is_ok() {
        std::thread::spawn(run)
            .join()
            .map_err(|_| anyhow!("update check worker thread panicked"))?
    } else {
        run()
    }
}
