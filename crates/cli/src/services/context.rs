use crate::config::AppConfig;
use crate::database::Database;
use crate::models::SessionContext;
use chrono::{Datelike, Duration, Local, Timelike, Utc};
use std::path::{Path, PathBuf};

/// Lookback window for `prev_connection_id` (30 minutes).
const PREV_SESSION_LOOKBACK_MINUTES: i64 = 30;

/// Capture launch context for a CLI session.
///
/// Only records `cwd` and `git_root` when `cfg.prediction.capture_cwd` is
/// enabled and the paths are valid UTF-8.
pub fn capture(db: &Database, cfg: &AppConfig) -> SessionContext {
    let mut ctx = capture_without_cwd(db);
    if cfg.prediction.capture_cwd
        && let Ok(cwd_path) = std::env::current_dir()
    {
        if let Some(cwd_str) = cwd_path.to_str() {
            ctx.cwd = Some(cwd_str.to_owned());
        }
        if let Some(git_root) = find_git_root(&cwd_path) {
            ctx.git_branch = find_git_branch(&git_root);
            if let Some(root_str) = git_root.to_str() {
                ctx.git_root = Some(root_str.to_owned());
            }
        }
    }
    ctx
}

/// Capture launch context without a working directory (used by the desktop GUI).
pub fn capture_without_cwd(db: &Database) -> SessionContext {
    let now_local = Local::now();
    let cutoff = Utc::now() - Duration::minutes(PREV_SESSION_LOOKBACK_MINUTES);
    let prev_connection_id = db.last_connection_since(cutoff).ok().flatten();

    SessionContext {
        cwd: None,
        git_root: None,
        git_branch: None,
        prev_connection_id,
        local_hour: Some(now_local.hour() as u8),
        local_weekday: Some(now_local.weekday().num_days_from_monday() as u8),
        network_context: detect_network_context(),
    }
}

/// Walk up from `start` looking for a `.git` entry (either a directory for a
/// normal repository or a file for a git worktree / submodule).
pub fn find_git_root(start: &Path) -> Option<PathBuf> {
    for ancestor in start.ancestors() {
        if ancestor.join(".git").exists() {
            return Some(ancestor.to_path_buf());
        }
    }
    None
}

/// Read the current git branch from `<git_root>/.git/HEAD` without spawning git.
/// Returns `None` for detached HEADs or unreadable entries.
pub fn find_git_branch(git_root: &Path) -> Option<String> {
    let dot_git = git_root.join(".git");
    let head_path = if dot_git.is_dir() {
        dot_git.join("HEAD")
    } else if dot_git.is_file() {
        let raw = std::fs::read_to_string(&dot_git).ok()?;
        let gitdir = raw.trim().strip_prefix("gitdir:")?.trim();
        let dir = Path::new(gitdir);
        let resolved = if dir.is_absolute() {
            dir.to_path_buf()
        } else {
            git_root.join(dir)
        };
        resolved.join("HEAD")
    } else {
        return None;
    };

    let head = std::fs::read_to_string(head_path).ok()?;
    let branch = head.trim().strip_prefix("ref: refs/heads/")?.trim();
    if branch.is_empty() {
        None
    } else {
        Some(branch.to_string())
    }
}

/// Detect local VPN/Tailscale/tunnel interfaces (Linux `/sys/class/net`) without
/// spawning subprocesses or performing network I/O.
pub fn detect_network_context() -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    #[cfg(target_os = "linux")]
    if let Ok(entries) = std::fs::read_dir("/sys/class/net") {
        let mut ifaces: Vec<String> = entries
            .filter_map(|e| e.ok())
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|name| is_vpn_or_overlay_iface(name))
            .collect();
        ifaces.sort();
        ifaces.dedup();
        if !ifaces.is_empty() {
            parts.push(format!("net:{}", ifaces.join(",")));
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(";"))
    }
}

#[cfg(any(target_os = "linux", test))]
fn is_vpn_or_overlay_iface(name: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "tailscale",
        "wg",
        "tun",
        "tap",
        "utun",
        "nordlynx",
        "zt",
        "cscotun",
        "ppp",
    ];
    PREFIXES.iter().any(|p| name.starts_with(p))
}

/// Replace a leading `$HOME` prefix with `~` for display.
pub fn abbreviate_home(path: &str) -> String {
    if let Some(home) = dirs::home_dir().and_then(|h| h.to_str().map(str::to_owned)) {
        let home = home.trim_end_matches('/');
        if !home.is_empty() {
            if path == home {
                return "~".to_string();
            }
            if let Some(rest) = path.strip_prefix(home)
                && rest.starts_with('/')
            {
                return format!("~{rest}");
            }
        }
    }
    path.to_string()
}

#[cfg(test)]
mod tests {
    use super::{find_git_branch, find_git_root, is_vpn_or_overlay_iface};
    use tempfile::tempdir;

    #[test]
    fn predictive_find_git_root() {
        // 1. `.git` directory found from a nested directory
        let repo_dir = tempdir().unwrap();
        std::fs::create_dir(repo_dir.path().join(".git")).unwrap();
        let nested = repo_dir.path().join("crates/cli/src");
        std::fs::create_dir_all(&nested).unwrap();
        assert_eq!(find_git_root(&nested), Some(repo_dir.path().to_path_buf()));

        // 2. `.git` file (worktree/submodule) found from a nested directory
        let wt_dir = tempdir().unwrap();
        std::fs::write(
            wt_dir.path().join(".git"),
            "gitdir: /tmp/main/.git/worktrees/wt\n",
        )
        .unwrap();
        let wt_nested = wt_dir.path().join("sub/dir");
        std::fs::create_dir_all(&wt_nested).unwrap();
        assert_eq!(find_git_root(&wt_nested), Some(wt_dir.path().to_path_buf()));

        // 3. No `.git` ancestor -> None
        let plain_dir = tempdir().unwrap();
        let plain_nested = plain_dir.path().join("a/b");
        std::fs::create_dir_all(&plain_nested).unwrap();
        assert_eq!(find_git_root(&plain_nested), None);
    }

    #[test]
    fn predictive_find_git_branch() {
        let repo_dir = tempdir().unwrap();
        std::fs::create_dir(repo_dir.path().join(".git")).unwrap();
        std::fs::write(
            repo_dir.path().join(".git/HEAD"),
            "ref: refs/heads/release/v2\n",
        )
        .unwrap();
        assert_eq!(
            find_git_branch(repo_dir.path()),
            Some("release/v2".to_string())
        );

        // Detached HEAD returns None
        std::fs::write(
            repo_dir.path().join(".git/HEAD"),
            "deadbeefdeadbeefdeadbeefdeadbeefdeadbeef\n",
        )
        .unwrap();
        assert_eq!(find_git_branch(repo_dir.path()), None);
    }

    #[test]
    fn predictive_vpn_iface_matching() {
        assert!(is_vpn_or_overlay_iface("tailscale0"));
        assert!(is_vpn_or_overlay_iface("wg0"));
        assert!(is_vpn_or_overlay_iface("tun0"));
        assert!(!is_vpn_or_overlay_iface("eth0"));
        assert!(!is_vpn_or_overlay_iface("lo"));
    }
}
