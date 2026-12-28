//! Shared subprocess-backed SFTP operations.
//!
//! The desktop GUI and CLI share a single implementation for remote
//! directory listing that shells out to the system `ssh` binary. The
//! pure-Rust `russh` SFTP subsystem lives separately in
//! [`crate::services::transport::sftp_impl`]; this module is the
//! subprocess-based path (works for direct connections, classic jump-host
//! bastions, and interactive Kerberos+bastion sessions).

use crate::config::AppConfig;
use crate::database::Database;
use crate::models::Connection;
use crate::services::transport::{ExecOptions, SshTransport, SubprocessTransport, TransportError};
use serde::{Deserialize, Serialize};
use std::process::{Command, Output};
use std::time::Duration;

mod interactive;
mod listing;
mod transfer;

use interactive::strip_ansi;
pub use listing::list_remote_directory;
pub use transfer::{
    create_remote_directory, delete_remote_entry, download_remote_file, rename_remote_entry,
};

#[cfg(test)]
use listing::{build_ls_argv, build_ls_command, parse_sftp_output};

pub(super) const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
pub(super) const OP_TIMEOUT: Duration = Duration::from_secs(30);
pub(super) const OP_MAX_OUTPUT_BYTES: usize = 64 * 1024;

/// A remote directory entry surfaced to callers (serde round-trips to the
/// desktop frontend unchanged).
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct RemoteFileEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub permissions: String,
    pub modified: String,
}

/// Askpass environment for GUI/non-interactive file operations.
///
/// A locked vault is an error (never swallowed into an empty env). An empty
/// vector means this connection has no stored credential.
pub(super) fn gui_askpass_env(
    config: &AppConfig,
    conn: &Connection,
) -> Result<Vec<(String, String)>, String> {
    crate::services::credentials::askpass_env(config, conn, false).map_err(|e| e.to_string())
}

/// True when native SFTP should fall back to SCP/askpass.
pub(super) fn sftp_should_fallback(err: &TransportError, password_in_use: bool) -> bool {
    matches!(err, TransportError::Fallback(_))
        || (password_in_use && matches!(err, TransportError::Permanent(_)))
}

/// Validate a remote path before passing it to SFTP or a remote shell command.
///
/// Rejects empty/whitespace-only paths, NUL bytes (`\0`), and newlines
/// (`\r`/`\n`). When `allow_root` is `false`, also rejects `/`, `~`, `.`, `..`,
/// and any path ending in `/.` or `/..` (with or without trailing slashes).
pub fn validate_remote_path(path: &str, allow_root: bool) -> Result<&str, String> {
    if path.contains(['\0', '\r', '\n']) {
        return Err("Remote path contains invalid control characters.".to_string());
    }
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("Remote path cannot be empty.".to_string());
    }
    if !allow_root {
        let normalized = trimmed.trim_end_matches('/');
        if normalized.is_empty()
            || matches!(normalized, "~" | "." | "..")
            || normalized.ends_with("/.")
            || normalized.ends_with("/..")
        {
            return Err(format!(
                "Refusing to operate on protected path '{trimmed}'."
            ));
        }
    }
    Ok(trimmed)
}

/// Resolve a connection by name from the database, refusing any host with an
/// unconfirmed team-sync redirect.
pub(super) fn resolve_connection(
    config: &AppConfig,
    connection_name: &str,
) -> Result<Connection, String> {
    let db = Database::new(config).map_err(|e| e.to_string())?;
    let conn = db
        .connection(connection_name)
        .map_err(|e| format!("Database error: {e}"))?
        .ok_or_else(|| format!("Connection '{connection_name}' not found."))?;
    if conn.pending_change.is_some() {
        // Same refusal as the terminal: no connection to a redirected host
        // until the team-sync change is confirmed.
        return Err(crate::services::pending::refusal(&conn));
    }
    Ok(conn)
}

pub(super) fn gui_exec_options(timeout: Duration) -> ExecOptions {
    ExecOptions {
        timeout: Some(timeout),
        max_output_bytes: Some(OP_MAX_OUTPUT_BYTES),
        connect_timeout: Some(CONNECT_TIMEOUT),
        non_interactive: true,
        cert_auth: None,
        control_dir: None,
    }
}

/// Single-quote a remote path for POSIX `sh`, preserving leading `~` / `~/`.
pub(super) fn quote_remote_path(path: &str) -> String {
    if path == "~" {
        return "~".to_string();
    }
    match path.strip_prefix("~/") {
        Some(rest) => format!("~/'{}'", rest.replace('\'', "'\"'\"'")),
        None => format!("'{}'", path.replace('\'', "'\"'\"'")),
    }
}

pub(super) async fn run_subprocess_op(
    config: &AppConfig,
    conn: &Connection,
    remote_cmd: &str,
) -> Result<(), String> {
    let sub = SubprocessTransport::new(config.clone());
    let opts = gui_exec_options(OP_TIMEOUT);
    let out = sub
        .exec_limited(conn, remote_cmd, &opts)
        .await
        .map_err(|e| e.to_string())?;

    if out.timed_out {
        return Err("Remote operation timed out.".to_string());
    }
    if out.exit_code == Some(0) {
        return Ok(());
    }

    let stderr = strip_ansi(&String::from_utf8_lossy(&out.stderr))
        .trim()
        .to_string();
    let stdout = strip_ansi(&String::from_utf8_lossy(&out.stdout))
        .trim()
        .to_string();
    let detail = if !stderr.is_empty() {
        stderr
    } else if !stdout.is_empty() {
        stdout
    } else {
        format!(
            "Remote command failed (exit code {}).",
            out.exit_code
                .map_or_else(|| "unknown".into(), |c| c.to_string())
        )
    };
    Err(detail)
}

/// List a remote directory for a stored connection.
///
/// Thin DB glue shared with the desktop GUI command; behavior (return shape,
/// entry fields, error strings) is identical to the previous GUI-local
/// implementation.
///
/// `config` is the caller's: its `auth.agent_socket`, when set, is the ssh-agent
/// the listing's `ssh` uses.
pub(super) fn run_command_with_timeout(
    cmd: &mut Command,
    timeout: Duration,
) -> Result<Output, String> {
    use std::io::Read;
    use std::process::Stdio;

    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("SSH command failed: {e}"))?;

    let mut stdout_pipe = child.stdout.take().ok_or("no stdout pipe")?;
    let mut stderr_pipe = child.stderr.take().ok_or("no stderr pipe")?;
    let stdout_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout_pipe.read_to_end(&mut buf);
        buf
    });
    let stderr_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr_pipe.read_to_end(&mut buf);
        buf
    });

    let deadline = std::time::Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_handle.join();
                    let _ = stderr_handle.join();
                    return Err("Remote directory listing timed out.".to_string());
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_handle.join();
                let _ = stderr_handle.join();
                return Err(format!("Wait failed: {e}"));
            }
        }
    };

    let stdout = stdout_handle.join().map_err(|_| "stdout thread panicked")?;
    let stderr = stderr_handle.join().map_err(|_| "stderr thread panicked")?;
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

#[cfg(test)]
mod tests;
