//! Locate the CLI executable that implements `bssh __askpass`.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{Context, Result, bail};

static CACHED_ASKPASS_BIN: OnceLock<PathBuf> = OnceLock::new();

/// Environment variable overriding the CLI executable used by the askpass
/// wrapper (useful for development builds and unusual GUI installs).
pub const ASKPASS_BIN_ENV: &str = "BSSH_ASKPASS_BIN";

fn is_cli_executable_name(name: &str) -> bool {
    matches!(
        name,
        "bayesian-ssh" | "bssh" | "bayesian-ssh.exe" | "bssh.exe"
    )
}

fn cli_file_in(dir: &Path) -> Option<PathBuf> {
    for candidate in ["bayesian-ssh", "bssh", "bayesian-ssh.exe", "bssh.exe"] {
        let path = dir.join(candidate);
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

fn cli_in_target_dir(target: &Path) -> Option<PathBuf> {
    cli_file_in(&target.join("debug")).or_else(|| cli_file_in(&target.join("release")))
}

/// Find the CLI next to a GUI binary, including Cargo `target/{debug,release}`
/// layouts used by `make gui-dev`.
fn find_cli_near(current_exe: &Path) -> Option<PathBuf> {
    let mut dir = current_exe.parent()?;
    if let Some(found) = cli_file_in(dir) {
        return Some(found);
    }
    for _ in 0..8 {
        if dir.file_name().and_then(|n| n.to_str()) == Some("target")
            && let Some(found) = cli_in_target_dir(dir)
        {
            return Some(found);
        }
        let nested_target = dir.join("target");
        if dir.join("Cargo.toml").is_file()
            && nested_target.is_dir()
            && let Some(found) = cli_in_target_dir(&nested_target)
        {
            return Some(found);
        }
        if matches!(
            dir.file_name().and_then(|n| n.to_str()),
            Some("debug" | "release")
        ) && let Some(profile_root) = dir.parent()
            && let Some(found) = cli_in_target_dir(profile_root)
        {
            return Some(found);
        }
        dir = dir.parent()?;
    }
    None
}

fn find_cli_on_path(path_env: &std::ffi::OsStr) -> Option<PathBuf> {
    for dir in std::env::split_paths(path_env) {
        if let Some(found) = cli_file_in(&dir) {
            return Some(found);
        }
    }
    None
}

fn find_cli_in_well_known_dirs() -> Option<PathBuf> {
    let mut dirs = vec![PathBuf::from("/usr/local/bin"), PathBuf::from("/usr/bin")];
    if let Some(home) = dirs::home_dir() {
        dirs.push(home.join(".local/bin"));
        dirs.push(home.join(".cargo/bin"));
    }
    dirs.into_iter().find_map(|dir| cli_file_in(&dir))
}

/// Pick an executable that understands the hidden `__askpass` subcommand.
///
/// The desktop app has its own executable (`bayesian-ssh-gpui`) that does not
/// implement `__askpass`, so it must point the wrapper at the CLI binary.
#[cfg(test)]
pub(super) fn select_askpass_binary(
    current_exe: &Path,
    override_bin: Option<&Path>,
    path_env: Option<&std::ffi::OsStr>,
) -> Result<PathBuf> {
    select_askpass_binary_with_fallback(current_exe, override_bin, path_env, false)
}

fn select_askpass_binary_with_fallback(
    current_exe: &Path,
    override_bin: Option<&Path>,
    path_env: Option<&std::ffi::OsStr>,
    search_well_known: bool,
) -> Result<PathBuf> {
    if let Some(bin) = override_bin.filter(|p| !p.as_os_str().is_empty()) {
        if bin.is_file() {
            return Ok(bin.to_path_buf());
        }
        bail!(
            "{} points at '{}', which is not an executable file",
            ASKPASS_BIN_ENV,
            bin.display()
        );
    }

    let name = current_exe
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if is_cli_executable_name(name) {
        return Ok(current_exe.to_path_buf());
    }

    if let Some(found) = find_cli_near(current_exe) {
        return Ok(found);
    }
    if let Some(path_env) = path_env
        && let Some(found) = find_cli_on_path(path_env)
    {
        return Ok(found);
    }
    if search_well_known && let Some(found) = find_cli_in_well_known_dirs() {
        return Ok(found);
    }

    bail!(
        "could not find the bssh CLI executable for stored-password askpass; \
         install it on PATH or set {}",
        ASKPASS_BIN_ENV
    );
}

pub(super) fn askpass_binary() -> Result<PathBuf> {
    let override_bin = std::env::var_os(ASKPASS_BIN_ENV).map(PathBuf::from);
    if override_bin.is_none()
        && let Some(cached) = CACHED_ASKPASS_BIN.get()
        && cached.is_file()
    {
        return Ok(cached.clone());
    }
    let current = std::env::current_exe().context("locate current bssh executable")?;
    let path_env = std::env::var_os("PATH");
    let resolved = select_askpass_binary_with_fallback(
        &current,
        override_bin.as_deref(),
        path_env.as_deref(),
        true,
    )?;
    if override_bin.is_none() {
        let _ = CACHED_ASKPASS_BIN.set(resolved.clone());
    }
    Ok(resolved)
}

/// Locate the `bssh` / `bayesian-ssh` CLI executable, even when invoked from the
/// desktop GUI binary (`bayesian-ssh-gpui`).
pub(crate) fn locate_cli_binary() -> Result<PathBuf> {
    let current = std::env::current_exe().context("locate current bssh executable")?;
    let path_env = std::env::var_os("PATH");
    select_askpass_binary_with_fallback(&current, None, path_env.as_deref(), true)
}

#[cfg(test)]
mod tests {
    #[test]
    fn credentials_askpass_binary_prefers_sibling_cli_for_gui_executable() {
        let dir = tempfile::tempdir().unwrap();
        let gui = dir.path().join("bayesian-ssh-gui");
        let cli = dir.path().join("bayesian-ssh");
        std::fs::write(&gui, b"").unwrap();
        std::fs::write(&cli, b"").unwrap();
        assert_eq!(super::select_askpass_binary(&gui, None, None).unwrap(), cli);
        assert_eq!(super::select_askpass_binary(&cli, None, None).unwrap(), cli);
    }

    #[test]
    fn credentials_askpass_binary_honors_override_and_reports_missing_cli() {
        let dir = tempfile::tempdir().unwrap();
        let gui = dir.path().join("bayesian-ssh-gui");
        let custom = dir.path().join("custom-bssh");
        std::fs::write(&gui, b"").unwrap();
        std::fs::write(&custom, b"").unwrap();
        assert_eq!(
            super::select_askpass_binary(&gui, Some(&custom), None).unwrap(),
            custom
        );
        let missing = dir.path().join("missing");
        assert!(super::select_askpass_binary(&gui, Some(&missing), None).is_err());
        assert!(super::select_askpass_binary(&gui, None, None).is_err());
    }

    #[test]
    fn credentials_askpass_finds_cli_for_packaged_desktop_and_gui_dev() {
        let packaged = tempfile::tempdir().unwrap();
        let gui = packaged.path().join("bayesian-ssh-gpui");
        let cli = packaged.path().join("bayesian-ssh");
        std::fs::write(&gui, b"").unwrap();
        std::fs::write(&cli, b"").unwrap();
        assert_eq!(super::select_askpass_binary(&gui, None, None).unwrap(), cli);

        let repo = tempfile::tempdir().unwrap();
        let debug = repo.path().join("target/debug");
        let release = repo.path().join("target/release");
        std::fs::create_dir_all(&debug).unwrap();
        std::fs::create_dir_all(&release).unwrap();
        let gui_dev = debug.join("bayesian-ssh-gui");
        let release_cli = release.join("bayesian-ssh");
        std::fs::write(&gui_dev, b"").unwrap();
        std::fs::write(&release_cli, b"").unwrap();
        assert_eq!(
            super::select_askpass_binary(&gui_dev, None, None).unwrap(),
            release_cli
        );
    }
}
