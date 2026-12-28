//! Standalone binary replacement, OS package installation, and smoke-testing.

use super::download::download_asset_to;
use super::{ApplyOutcome, ElevationMode, InstallCtx, PackageKind, UpdateProgress};
use crate::services::update::github::standalone_asset_name;
use crate::services::update::verify::verify_file_checksum;
use anyhow::{Context, Result, bail};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(super) async fn install_standalone(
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

pub(super) async fn install_package(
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

pub(super) fn set_mode(path: &Path, mode: u32) -> Result<()> {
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
