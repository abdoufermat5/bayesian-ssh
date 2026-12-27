use crate::config::AppConfig;
use anyhow::{Context, Result, anyhow};
use std::path::{Path, PathBuf};
use std::process::Command;

const GPUI_BINARIES: [&str; 2] = ["bayesian-ssh-gpui", "bssh-gpui"];
const LEGACY_BINARIES: [&str; 3] = ["bayesian-ssh-gui", "bssh-gui", "bayesian-ssh-desktop"];
const DEFAULT_BINARIES: [&str; 5] = [
    "bayesian-ssh-gpui",
    "bssh-gpui",
    "bayesian-ssh-gui",
    "bssh-gui",
    "bayesian-ssh-desktop",
];

fn candidate_binaries(legacy: bool, gpui: bool) -> &'static [&'static str] {
    if gpui {
        &GPUI_BINARIES
    } else if legacy {
        &LEGACY_BINARIES
    } else {
        &DEFAULT_BINARIES
    }
}

/// Launch the desktop app detached in the background
pub async fn execute(legacy: bool, gpui: bool, _config: AppConfig) -> Result<()> {
    let candidates = candidate_binaries(legacy, gpui);

    // Prefer the GUI installed/built next to this executable (same install or
    // cargo target dir, so versions match), then fall back to PATH. The
    // current working directory is deliberately never searched: running
    // `bssh desktop` inside an untrusted checkout must not execute a
    // `target/*/bayesian-ssh-gui` planted there.
    let bin_path = find_next_to_current_exe(candidates)
        .or_else(|| candidates.iter().find_map(|bin| find_in_path(bin)))
        .ok_or_else(|| {
            if gpui {
                anyhow!(
                    "Could not find 'bayesian-ssh-gpui' (or 'bssh-gpui') next to this executable or in PATH.\n\
                     Please build the GPUI desktop app ('cargo build --release -p bayesian-ssh-gpui') \
                     or pass '--legacy' to launch the Tauri GUI."
                )
            } else if legacy {
                anyhow!(
                    "Could not find 'bayesian-ssh-gui' (or 'bssh-gui' / 'bayesian-ssh-desktop') next to this executable or in PATH.\n\
                     Please build the legacy Tauri desktop app using 'make release' or 'make build', \
                     or pass '--gpui' to launch the GPUI desktop app."
                )
            } else {
                anyhow!(
                    "Could not find a desktop GUI binary ('bayesian-ssh-gpui' or 'bayesian-ssh-gui') next to this executable or in PATH.\n\
                     Please build the GPUI desktop app ('cargo build --release -p bayesian-ssh-gpui') \
                     or the legacy Tauri desktop app ('make release' or 'make build')."
                )
            }
        })?;

    println!("Launching {} in the background...", bin_path.display());

    let mut cmd = Command::new(&bin_path);
    cmd.stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .stdin(std::process::Stdio::null());

    // Detach the child process group so closing terminal does not kill the child
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }

    cmd.spawn()
        .with_context(|| format!("failed to launch {}", bin_path.display()))?;

    Ok(())
}

/// Look for the GUI in the directory of the running executable, then in a
/// sibling `release` directory (cargo `target/debug` → `target/release`).
fn find_next_to_current_exe(candidates: &[&str]) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let exe_dir = exe.parent()?;
    let release_dir = exe_dir.parent().map(|p| p.join("release"));
    std::iter::once(exe_dir.to_path_buf())
        .chain(release_dir)
        .find_map(|dir| find_in_dir(&dir, candidates))
}

fn find_in_dir(dir: &Path, candidates: &[&str]) -> Option<PathBuf> {
    candidates
        .iter()
        .map(|bin| dir.join(bin))
        .find(|candidate| candidate.is_file())
}

fn find_in_path(bin_name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths)
        // Empty/relative PATH entries resolve against the CWD; skip them.
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(bin_name))
        .find(|candidate| candidate.is_file())
}

#[cfg(test)]
mod tests {
    use super::candidate_binaries;

    #[test]
    fn binary_search_order_respects_flags() {
        assert_eq!(
            candidate_binaries(false, false),
            &[
                "bayesian-ssh-gpui",
                "bssh-gpui",
                "bayesian-ssh-gui",
                "bssh-gui",
                "bayesian-ssh-desktop",
            ]
        );
        assert_eq!(
            candidate_binaries(false, true),
            &["bayesian-ssh-gpui", "bssh-gpui"]
        );
        assert_eq!(
            candidate_binaries(true, false),
            &["bayesian-ssh-gui", "bssh-gui", "bayesian-ssh-desktop"]
        );
    }
}
