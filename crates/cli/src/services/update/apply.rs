//! Download, verify, smoke-test, and atomically apply a GitHub release.

use super::detect::InstallMethod;
use super::github::{
    ReleaseAsset, ReleaseInfo, build_github_client, deb_asset_name, rpm_asset_name,
    standalone_asset_name, target_os_arch,
};
use super::semver::{is_newer, is_valid_release_tag};
use super::verify::{
    CosignStatus, VerificationReport, is_cosign_available, parse_sha256sums, verify_cosign_bundle,
    verify_file_checksum,
};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const SHA256SUMS_ASSET: &str = "SHA256SUMS";
const COSIGN_BUNDLE_ASSET: &str = "SHA256SUMS.sigstore.json";
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);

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

struct InstallCtx<'a> {
    client: &'a reqwest::Client,
    release: &'a ReleaseInfo,
    stage_dir: &'a Path,
    sums: &'a HashMap<String, String>,
    opts: &'a ApplyOptions,
    verification: VerificationReport,
    on_progress: &'a (dyn Fn(UpdateProgress) + Send + Sync),
}

#[derive(Clone, Copy)]
enum PackageKind {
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

async fn download_and_verify_manifest(
    client: &reqwest::Client,
    release: &ReleaseInfo,
    stage_dir: &Path,
    opts: &ApplyOptions,
    on_progress: &(dyn Fn(UpdateProgress) + Send + Sync),
) -> Result<(HashMap<String, String>, CosignStatus)> {
    let sums_asset = release
        .find_asset(SHA256SUMS_ASSET)
        .with_context(|| format!("release {} is missing {SHA256SUMS_ASSET}", release.tag_name))?;
    let sums_path = stage_dir.join(SHA256SUMS_ASSET);
    download_asset_to(client, sums_asset, &sums_path, on_progress).await?;

    let cosign_status = if is_cosign_available() || opts.require_signature {
        match release.find_asset(COSIGN_BUNDLE_ASSET) {
            Some(bundle_asset) => {
                let bundle_path = stage_dir.join(COSIGN_BUNDLE_ASSET);
                download_asset_to(client, bundle_asset, &bundle_path, on_progress).await?;
                verify_cosign_bundle(&sums_path, &bundle_path, opts.require_signature)?
            }
            None if opts.require_signature => {
                bail!(
                    "release {} is missing {COSIGN_BUNDLE_ASSET}",
                    release.tag_name
                );
            }
            None => CosignStatus::SkippedNoCosign,
        }
    } else {
        CosignStatus::SkippedNoCosign
    };

    let raw =
        std::fs::read_to_string(&sums_path).context("failed to read downloaded SHA256SUMS")?;
    let sums = parse_sha256sums(&raw);
    if sums.is_empty() {
        bail!("downloaded {SHA256SUMS_ASSET} contained no valid checksums");
    }
    Ok((sums, cosign_status))
}

async fn install_standalone(
    ctx: &InstallCtx<'_>,
    os: &str,
    arch: &str,
    install_dir: &Path,
    install_gui: bool,
    install_mux: bool,
    writable: bool,
) -> Result<ApplyOutcome> {
    let mut bins = vec!["bayesian-ssh"];
    if install_gui {
        bins.push("bayesian-ssh-gpui");
    }
    if install_mux {
        bins.push("bssh-mux");
    }

    // Download and verify every binary BEFORE touching install_dir.
    let mut staged: Vec<(&str, PathBuf)> = Vec::with_capacity(bins.len());
    for bin in bins {
        let asset_name = standalone_asset_name(bin, os, arch);
        let asset = ctx.release.find_asset(&asset_name).with_context(|| {
            format!(
                "release {} is missing asset '{asset_name}'",
                ctx.release.tag_name
            )
        })?;
        let dest = ctx.stage_dir.join(&asset_name);
        download_asset_to(ctx.client, asset, &dest, ctx.on_progress).await?;
        (ctx.on_progress)(UpdateProgress::Verifying);
        verify_file_checksum(&dest, &asset_name, ctx.sums)?;
        set_mode(&dest, 0o755)?;
        staged.push((bin, dest));
    }

    smoke_test_binary(&staged[0].1)?;
    (ctx.on_progress)(UpdateProgress::Installing);

    if writable {
        for (bin, src) in &staged {
            let target = install_dir.join(bin);
            let tmp = install_dir.join(format!(".{bin}.update-{}", std::process::id()));
            std::fs::copy(src, &tmp).with_context(|| {
                format!("failed to copy '{bin}' into '{}'", install_dir.display())
            })?;
            set_mode(&tmp, 0o755)?;
            if let Ok(f) = File::open(&tmp) {
                let _ = f.sync_all();
            }
            std::fs::rename(&tmp, &target).with_context(|| {
                let _ = std::fs::remove_file(&tmp);
                format!("failed to replace '{}'", target.display())
            })?;
        }
    } else {
        let Some(elevator) = resolve_elevator(ctx.opts.elevation) else {
            return Ok(ApplyOutcome::ManualCommandRequired {
                command: "curl -fsSL https://bssh.abdoufermat.dev/install.sh | bash".into(),
                downloaded_path: None,
                reason: "Privilege elevator (pkexec/sudo) is not available.".into(),
            });
        };
        let mut script = String::from("set -eu\n");
        let mut args: Vec<String> = Vec::new();
        for (idx, (bin, src)) in staged.iter().enumerate() {
            let (s_idx, d_idx) = (idx * 2 + 1, idx * 2 + 2);
            script.push_str(&format!("install -m 0755 \"${s_idx}\" \"${d_idx}\"\n"));
            args.push(src.to_string_lossy().into_owned());
            args.push(install_dir.join(bin).to_string_lossy().into_owned());
        }
        let bssh_link = install_dir.join("bssh");
        if bssh_link.exists() || bssh_link.is_symlink() {
            let (s_idx, d_idx) = (args.len() + 1, args.len() + 2);
            script.push_str(&format!("ln -sf \"${s_idx}\" \"${d_idx}\"\n"));
            args.push(
                install_dir
                    .join("bayesian-ssh")
                    .to_string_lossy()
                    .into_owned(),
            );
            args.push(bssh_link.to_string_lossy().into_owned());
        }
        let status = Command::new(elevator)
            .args(["sh", "-c", &script, "bssh-update"])
            .args(&args)
            .status()
            .with_context(|| format!("failed to invoke '{elevator}' to install binaries"))?;
        if !status.success() {
            bail!("elevated install exited with status {status}");
        }
    }

    Ok(ApplyOutcome::Installed {
        version: ctx.release.version.clone(),
        verification: ctx.verification.clone(),
        needs_restart: install_gui,
    })
}

async fn install_package(
    ctx: &InstallCtx<'_>,
    asset_name: &str,
    kind: PackageKind,
) -> Result<ApplyOutcome> {
    let asset = ctx.release.find_asset(asset_name).with_context(|| {
        format!(
            "release {} is missing package '{asset_name}'",
            ctx.release.tag_name
        )
    })?;
    let pkg_path = ctx.stage_dir.join(asset_name);
    download_asset_to(ctx.client, asset, &pkg_path, ctx.on_progress).await?;
    (ctx.on_progress)(UpdateProgress::Verifying);
    verify_file_checksum(&pkg_path, asset_name, ctx.sums)?;
    set_mode(ctx.stage_dir, 0o755)?;
    set_mode(&pkg_path, 0o644)?;

    let Some(elevator) = resolve_elevator(ctx.opts.elevation) else {
        let saved = persist_verified_package(&pkg_path, asset_name)?;
        let cmd = match kind {
            PackageKind::Deb => format!("sudo apt install --reinstall {}", saved.display()),
            PackageKind::Rpm => format!("sudo dnf install {}", saved.display()),
        };
        return Ok(ApplyOutcome::ManualCommandRequired {
            command: cmd,
            downloaded_path: Some(saved),
            reason: "Privilege elevator (pkexec) is not installed; package verified and saved."
                .into(),
        });
    };

    (ctx.on_progress)(UpdateProgress::Installing);
    let mut cmd = Command::new(elevator);
    match kind {
        PackageKind::Deb => {
            cmd.args(["apt-get", "install", "-y"]);
            if ctx.opts.force {
                cmd.arg("--allow-downgrades");
            }
            cmd.arg(&pkg_path);
        }
        PackageKind::Rpm => {
            cmd.args(["dnf", "install", "-y"]).arg(&pkg_path);
        }
    }
    let status = cmd
        .status()
        .with_context(|| format!("failed to run '{elevator}' package installer"))?;
    if !status.success() {
        bail!("package installer exited with status {status}");
    }
    Ok(ApplyOutcome::Installed {
        version: ctx.release.version.clone(),
        verification: ctx.verification.clone(),
        needs_restart: ctx.opts.include_gui,
    })
}

async fn download_asset_to(
    client: &reqwest::Client,
    asset: &ReleaseAsset,
    dest: &Path,
    on_progress: &(dyn Fn(UpdateProgress) + Send + Sync),
) -> Result<()> {
    if !asset.download_url.starts_with("https://") {
        bail!("refusing non-HTTPS download URL for '{}'", asset.name);
    }
    let mut resp = client
        .get(&asset.download_url)
        .send()
        .await
        .with_context(|| format!("failed to download '{}'", asset.name))?;
    if !resp.status().is_success() {
        bail!(
            "download of '{}' failed with HTTP {}",
            asset.name,
            resp.status()
        );
    }
    let total = resp
        .content_length()
        .or((asset.size > 0).then_some(asset.size));
    let mut file =
        File::create(dest).with_context(|| format!("failed to create '{}'", dest.display()))?;
    let mut done = 0u64;
    while let Some(chunk) = resp
        .chunk()
        .await
        .with_context(|| format!("stream error downloading '{}'", asset.name))?
    {
        file.write_all(&chunk)
            .with_context(|| format!("failed to write '{}'", dest.display()))?;
        done = done.saturating_add(chunk.len() as u64);
        on_progress(UpdateProgress::Downloading {
            asset: asset.name.clone(),
            bytes_done: done,
            bytes_total: total,
        });
    }
    file.flush()
        .with_context(|| format!("failed to flush '{}'", dest.display()))
}

fn smoke_test_binary(path: &Path) -> Result<()> {
    let out = Command::new(path)
        .arg("--version")
        .output()
        .with_context(|| {
            format!(
                "failed to smoke-test downloaded binary '{}'",
                path.display()
            )
        })?;
    if !out.status.success() {
        bail!(
            "downloaded binary failed `--version` smoke test (exit {})",
            out.status
        );
    }
    Ok(())
}

fn persist_verified_package(src: &Path, asset_name: &str) -> Result<PathBuf> {
    let base = dirs::cache_dir()
        .unwrap_or_else(|| PathBuf::from(".cache"))
        .join("bayesian-ssh")
        .join("updates");
    std::fs::create_dir_all(&base)
        .with_context(|| format!("failed to create '{}'", base.display()))?;
    set_mode(&base, 0o755)?;
    let dest = base.join(asset_name);
    std::fs::copy(src, &dest)
        .with_context(|| format!("failed to copy verified package to '{}'", dest.display()))?;
    set_mode(&dest, 0o644)?;
    Ok(dest)
}

fn resolve_elevator(mode: ElevationMode) -> Option<&'static str> {
    let bin = match mode {
        ElevationMode::CliSudo => "sudo",
        ElevationMode::GuiPkexec => "pkexec",
    };
    command_exists(bin).then_some(bin)
}

fn command_exists(bin: &str) -> bool {
    let Some(paths) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&paths).any(|dir| {
        let candidate = dir.join(bin);
        if !candidate.is_file() {
            return false;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::metadata(&candidate).is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
        }
        #[cfg(not(unix))]
        {
            true
        }
    })
}

fn set_mode(path: &Path, mode: u32) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
            .with_context(|| format!("failed to chmod {mode:o} '{}'", path.display()))?;
    }
    #[cfg(not(unix))]
    let _ = (path, mode);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::update::detect::InstallMethod;

    fn sample_opts() -> ApplyOptions {
        ApplyOptions {
            elevation: ElevationMode::CliSudo,
            include_gui: false,
            require_signature: false,
            force: false,
        }
    }

    fn sample_release(tag: &str, version: &str) -> ReleaseInfo {
        ReleaseInfo {
            tag_name: tag.into(),
            version: version.into(),
            prerelease: version.contains('-'),
            html_url: String::new(),
            published_at: None,
            body: String::new(),
            assets: Vec::new(),
        }
    }

    #[test]
    fn non_in_app_install_returns_manual_command() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let out = rt
            .block_on(apply_release(
                &sample_release("v99.0.0", "99.0.0"),
                &InstallMethod::Snap,
                &sample_opts(),
                &|_| {},
            ))
            .unwrap();
        assert!(
            matches!(out, ApplyOutcome::ManualCommandRequired { ref command, .. } if command == "sudo snap refresh bayesian-ssh")
        );
    }

    #[test]
    fn same_version_short_circuits_as_up_to_date() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let ver = env!("CARGO_PKG_VERSION");
        let out = rt
            .block_on(apply_release(
                &sample_release(&format!("v{ver}"), ver),
                &InstallMethod::Snap,
                &sample_opts(),
                &|_| {},
            ))
            .unwrap();
        assert_eq!(
            out,
            ApplyOutcome::AlreadyUpToDate {
                version: ver.to_string()
            }
        );
    }
}
