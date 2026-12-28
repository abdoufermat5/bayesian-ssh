use super::{AppConfig, MAX_ENV_NAME_LEN};
use anyhow::Result;

impl AppConfig {
    /// Validate an environment name before it is joined onto the
    /// `environments/` directory. Names come from `--env`, the
    /// `active_env` file, the desktop UI and imported backups, so anything
    /// that could escape the directory (`..`, separators, absolute paths)
    /// must be rejected.
    pub fn validate_env_name(name: &str) -> Result<()> {
        let valid = !name.is_empty()
            && name.len() <= MAX_ENV_NAME_LEN
            && !name.starts_with('.')
            && name.trim() == name
            && !name
                .chars()
                .any(|c| matches!(c, '/' | '\\' | ':') || c.is_control());
        if !valid {
            anyhow::bail!(
                "invalid environment name '{}': use up to {MAX_ENV_NAME_LEN} characters, \
                 no path separators, ':' or leading '.'",
                name.escape_debug()
            );
        }
        Ok(())
    }
}

/// Ensure `path` exists as a directory with mode `0o700` (on Unix).
///
/// Fast-paths when the directory already exists with `0o700` via a single
/// `symlink_metadata` check, skipping both `create_dir_all` and `chmod`.
pub fn ensure_secure_dir(path: &std::path::Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::symlink_metadata(path)
            && meta.is_dir()
        {
            if (meta.permissions().mode() & 0o7777) != 0o700 {
                enforce_secure_dir(path);
            }
            return Ok(());
        }
    }
    #[cfg(not(unix))]
    if path.is_dir() {
        return Ok(());
    }
    std::fs::create_dir_all(path)?;
    enforce_secure_dir(path);
    Ok(())
}

pub fn enforce_secure_dir(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::symlink_metadata(path)
            && meta.is_dir()
            && (meta.permissions().mode() & 0o7777) == 0o700
        {
            return;
        }
        if let Err(e) = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)) {
            eprintln!("[warn] failed to chmod 700 '{}': {e}", path.display());
        }
    }
    let _ = path;
}

pub fn enforce_secure_file(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::symlink_metadata(path)
            && meta.is_file()
            && (meta.permissions().mode() & 0o7777) == 0o600
        {
            return;
        }
        if let Err(e) = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)) {
            eprintln!("[warn] failed to chmod 600 '{}': {e}", path.display());
        }
    }
    let _ = path;
}

/// Atomically write `content` to `path` via a temp file + rename.
///
/// Unlike `fs::write` (which truncates the destination in place), this
/// guarantees the destination is either fully replaced or untouched, even
/// if the process is killed mid-write. Uses `tempfile::NamedTempFile` so
/// the temp file is world-unique, created 0600 and cleaned up automatically.
pub fn atomic_write(path: &std::path::Path, content: &str) -> Result<()> {
    use std::io::Write;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));

    let mut tmp = tempfile::NamedTempFile::new_in(parent)
        .map_err(|e| anyhow::anyhow!("create temp config file: {e}"))?;
    tmp.write_all(content.as_bytes())
        .map_err(|e| anyhow::anyhow!("write temp config: {e}"))?;
    tmp.flush()
        .map_err(|e| anyhow::anyhow!("flush temp config: {e}"))?;
    tmp.as_file().sync_all().ok();

    tmp.persist(path)
        .map_err(|e| anyhow::anyhow!("rename temp config into place: {}", e.error))?;
    Ok(())
}
