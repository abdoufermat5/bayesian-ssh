//! Remote file download and directory mutation operations.

use super::{
    OP_TIMEOUT, gui_askpass_env, gui_exec_options, quote_remote_path, resolve_connection,
    run_subprocess_op, sftp_should_fallback, validate_remote_path,
};
use crate::config::AppConfig;
use crate::services::transfer::TransferService;
use std::path::Path;

/// Download a single remote file to `local_path`, returning bytes written.
///
/// Uses native SFTP when available for the connection (falling back to SCP if
/// the native transport requests fallback or SFTP is unavailable).
pub async fn download_remote_file(
    config: &AppConfig,
    connection_name: &str,
    remote_path: &str,
    local_path: &Path,
) -> Result<u64, String> {
    let path = validate_remote_path(remote_path, false)?;
    let conn = resolve_connection(config, connection_name)?;
    let password_in_use = !gui_askpass_env(config, &conn)?.is_empty();
    let transfer = TransferService::new(config.clone()).map_err(|e| e.to_string())?;

    if transfer.has_sftp(&conn) {
        let opts = gui_exec_options(OP_TIMEOUT);
        match transfer.open_sftp_limited(&conn, &opts).await {
            Ok(sftp) => {
                return transfer
                    .download_on(sftp, &conn, path, local_path, None)
                    .await
                    .map_err(|e| e.to_string());
            }
            Err(e) if sftp_should_fallback(&e, password_in_use) => {
                // Native SFTP unavailable, or password-host auth failed: SCP/askpass.
            }
            Err(e) => return Err(e.to_string()),
        }
    }

    transfer
        .scp_download(&conn, path, local_path, false)
        .await
        .map_err(|e| e.to_string())?;
    let bytes = tokio::fs::metadata(local_path)
        .await
        .map(|m| m.len())
        .unwrap_or(0);
    Ok(bytes)
}

/// Create a remote directory.
///
/// Uses native `SftpSession::mkdir` when SFTP is available, falling back to
/// `mkdir -p -- '<escaped>'` over subprocess `ssh` (supporting direct, jump
/// host, and interactive Kerberos+bastion sessions).
pub async fn create_remote_directory(
    config: &AppConfig,
    connection_name: &str,
    remote_path: &str,
) -> Result<(), String> {
    let path = validate_remote_path(remote_path, false)?;
    let conn = resolve_connection(config, connection_name)?;
    let password_in_use = !gui_askpass_env(config, &conn)?.is_empty();
    let transfer = TransferService::new(config.clone()).map_err(|e| e.to_string())?;

    if transfer.has_sftp(&conn) {
        let opts = gui_exec_options(OP_TIMEOUT);
        match transfer.open_sftp_limited(&conn, &opts).await {
            Ok(sftp) => {
                return tokio::time::timeout(OP_TIMEOUT, sftp.mkdir(path, 0o755))
                    .await
                    .map_err(|_| "Remote mkdir timed out.".to_string())?
                    .map_err(|e| e.to_string());
            }
            Err(e) if sftp_should_fallback(&e, password_in_use) => {}
            Err(e) => return Err(e.to_string()),
        }
    }

    let cmd = format!("mkdir -p -- {}", quote_remote_path(path));
    run_subprocess_op(config, &conn, &cmd).await
}

/// Rename or move a remote file or directory.
///
/// Uses native `SftpSession::rename` when SFTP is available, falling back to
/// `mv -- '<from>' '<to>'` over subprocess `ssh`.
pub async fn rename_remote_entry(
    config: &AppConfig,
    connection_name: &str,
    from_path: &str,
    to_path: &str,
) -> Result<(), String> {
    let from = validate_remote_path(from_path, false)?;
    let to = validate_remote_path(to_path, false)?;
    if from == to {
        return Ok(());
    }
    let conn = resolve_connection(config, connection_name)?;
    let password_in_use = !gui_askpass_env(config, &conn)?.is_empty();
    let transfer = TransferService::new(config.clone()).map_err(|e| e.to_string())?;

    if transfer.has_sftp(&conn) {
        let opts = gui_exec_options(OP_TIMEOUT);
        match transfer.open_sftp_limited(&conn, &opts).await {
            Ok(sftp) => {
                return tokio::time::timeout(OP_TIMEOUT, sftp.rename(from, to))
                    .await
                    .map_err(|_| "Remote rename timed out.".to_string())?
                    .map_err(|e| e.to_string());
            }
            Err(e) if sftp_should_fallback(&e, password_in_use) => {}
            Err(e) => return Err(e.to_string()),
        }
    }

    let cmd = format!(
        "mv -- {} {}",
        quote_remote_path(from),
        quote_remote_path(to)
    );
    run_subprocess_op(config, &conn, &cmd).await
}

/// Delete a remote file or empty directory (strictly non-recursive).
///
/// Uses native `SftpSession::remove` when SFTP is available, falling back to
/// `rmdir -- '<path>'` when `is_dir` is `true` or `rm -- '<path>'` otherwise.
pub async fn delete_remote_entry(
    config: &AppConfig,
    connection_name: &str,
    remote_path: &str,
    is_dir: bool,
) -> Result<(), String> {
    let path = validate_remote_path(remote_path, false)?;
    let conn = resolve_connection(config, connection_name)?;
    let password_in_use = !gui_askpass_env(config, &conn)?.is_empty();
    let transfer = TransferService::new(config.clone()).map_err(|e| e.to_string())?;

    if transfer.has_sftp(&conn) {
        let opts = gui_exec_options(OP_TIMEOUT);
        match transfer.open_sftp_limited(&conn, &opts).await {
            Ok(sftp) => {
                return tokio::time::timeout(OP_TIMEOUT, sftp.remove(path))
                    .await
                    .map_err(|_| "Remote delete timed out.".to_string())?
                    .map_err(|e| e.to_string());
            }
            Err(e) if sftp_should_fallback(&e, password_in_use) => {}
            Err(e) => return Err(e.to_string()),
        }
    }

    let cmd = if is_dir {
        format!("rmdir -- {}", quote_remote_path(path))
    } else {
        format!("rm -- {}", quote_remote_path(path))
    };
    run_subprocess_op(config, &conn, &cmd).await
}
