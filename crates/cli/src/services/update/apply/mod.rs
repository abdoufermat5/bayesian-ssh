//! Download, verify, smoke-test, and atomically apply a GitHub release.

use super::detect::InstallMethod;
use super::github::{
    ReleaseInfo, build_github_client, deb_asset_name, rpm_asset_name, target_os_arch,
};
use super::semver::{is_newer, is_valid_release_tag};
use super::verify::VerificationReport;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

mod download;
mod install;

use download::{DOWNLOAD_TIMEOUT, download_and_verify_manifest};
use install::{install_package, install_standalone, set_mode};

const SHA256SUMS_ASSET: &str = "SHA256SUMS";
const COSIGN_BUNDLE_ASSET: &str = "SHA256SUMS.sigstore.json";

/// Progress milestones emitted during [`apply_release`].
#[derive(Debug, Clone)]
pub enum UpdateProgress {
    Checking,
    Downloading {
        asset: String,
        bytes_done: u64,
        bytes_total: Option<u64>,
    },
    Verifying,
    Installing,
    Complete {
        version: String,
        needs_restart: bool,
    },
    Failed(String),
}

/// Privilege-elevation strategy when writing outside user-owned directories.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElevationMode {
    CliSudo,
    GuiPkexec,
}

/// Options controlling how [`apply_release`] verifies and installs an update.
#[derive(Debug, Clone)]
pub struct ApplyOptions {
    pub elevation: ElevationMode,
    pub include_gui: bool,
    pub require_signature: bool,
    pub force: bool,
}

/// Terminal outcome returned by [`apply_release`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ApplyOutcome {
    Installed {
        version: String,
        verification: VerificationReport,
        needs_restart: bool,
    },
    ManualCommandRequired {
        command: String,
        downloaded_path: Option<PathBuf>,
        reason: String,
    },
    AlreadyUpToDate {
        version: String,
    },
}

pub(super) struct InstallCtx<'a> {
    pub(super) client: &'a reqwest::Client,
    pub(super) release: &'a ReleaseInfo,
    pub(super) stage_dir: &'a Path,
    pub(super) sums: &'a HashMap<String, String>,
    pub(super) opts: &'a ApplyOptions,
    pub(super) verification: VerificationReport,
    pub(super) on_progress: &'a (dyn Fn(UpdateProgress) + Send + Sync),
}

#[derive(Clone, Copy)]
pub(super) enum PackageKind {
    Deb,
    Rpm,
}

/// Download, verify, and apply `release` according to `method` and `opts`.
pub async fn apply_release(
    release: &ReleaseInfo,
    method: &InstallMethod,
    opts: &ApplyOptions,
    on_progress: &(dyn Fn(UpdateProgress) + Send + Sync),
) -> Result<ApplyOutcome> {
    let result = apply_release_inner(release, method, opts, on_progress).await;
    if let Err(ref err) = result {
        on_progress(UpdateProgress::Failed(err.to_string()));
    }
    result
}

async fn apply_release_inner(
    release: &ReleaseInfo,
    method: &InstallMethod,
    opts: &ApplyOptions,
    on_progress: &(dyn Fn(UpdateProgress) + Send + Sync),
) -> Result<ApplyOutcome> {
    let current = env!("CARGO_PKG_VERSION");
    if !opts.force && !is_newer(&release.tag_name, current) {
        return Ok(ApplyOutcome::AlreadyUpToDate {
            version: current.to_string(),
        });
    }
    if !method.supports_in_app_install() {
        let command = method
            .native_upgrade_command(&release.tag_name)
            .unwrap_or_else(|| "Rebuild from source using your development workflow.".into());
        return Ok(ApplyOutcome::ManualCommandRequired {
            command,
            downloaded_path: None,
            reason: format!(
                "{} installations cannot be replaced automatically.",
                method.display_label()
            ),
        });
    }
    if !is_valid_release_tag(&release.tag_name) {
        bail!(
            "refusing to install release with invalid tag '{}'",
            release.tag_name
        );
    }

    let (os, arch) = target_os_arch()?;
    let client = build_github_client(DOWNLOAD_TIMEOUT)?;
    let stage = tempfile::tempdir().context("failed to create temporary staging directory")?;
    set_mode(stage.path(), 0o755)?;

    on_progress(UpdateProgress::Verifying);
    let (sums, cosign_status) =
        download_and_verify_manifest(&client, release, stage.path(), opts, on_progress).await?;
    let ctx = InstallCtx {
        client: &client,
        release,
        stage_dir: stage.path(),
        sums: &sums,
        opts,
        verification: VerificationReport {
            sha256_verified: true,
            cosign_status,
        },
        on_progress,
    };

    let outcome = match method {
        InstallMethod::StandaloneBinary {
            install_dir,
            has_gui,
            has_mux,
            writable,
        } => {
            install_standalone(
                &ctx,
                os,
                arch,
                install_dir,
                *has_gui && opts.include_gui,
                *has_mux,
                *writable,
            )
            .await?
        }
        InstallMethod::DebianPackage { package_name } => {
            let asset = deb_asset_name(package_name, &release.version, arch);
            install_package(&ctx, &asset, PackageKind::Deb).await?
        }
        InstallMethod::RpmPackage { package_name } => {
            let asset = rpm_asset_name(package_name, &release.version, arch);
            install_package(&ctx, &asset, PackageKind::Rpm).await?
        }
        _ => unreachable!("non-in-app methods returned early"),
    };

    if let ApplyOutcome::Installed {
        ref version,
        needs_restart,
        ..
    } = outcome
    {
        on_progress(UpdateProgress::Complete {
            version: version.clone(),
            needs_restart,
        });
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests;
