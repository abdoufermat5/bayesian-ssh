use super::{CommandError, run_blocking};
use serde::Serialize;
use tauri::AppHandle;

use crate::tray;

// Closing sessions kills their children (blocking): keep it off both the main
// thread and Tokio async workers.
#[tauri::command]
pub async fn quit_app(app: AppHandle) -> Result<(), CommandError> {
    run_blocking(move || {
        tray::quit_application(&app);
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn force_quit_app(app: AppHandle) -> Result<(), CommandError> {
    run_blocking(move || {
        tray::force_quit_application(&app);
        Ok(())
    })
    .await
}

#[derive(Serialize)]
pub struct EnvStatus {
    pub ssh_agent_available: bool,
    pub ssh_auth_sock: Option<String>,
    pub kerberos_available: bool,
    pub krb5_ccname: Option<String>,
    pub warnings: Vec<String>,
}

/// Returns the current SSH agent / Kerberos environment status so the frontend
/// can display a dismissible warning when these are missing.
#[tauri::command]
pub async fn get_env_status() -> Result<EnvStatus, CommandError> {
    run_blocking(|| {
        let ssh_auth_sock = crate::agent_socket::current();
        let krb5_ccname = std::env::var("KRB5CCNAME").ok();

        let ssh_agent_available = ssh_auth_sock
            .as_deref()
            .is_some_and(|s| std::path::Path::new(s).exists());

        let kerberos_available = krb5_ccname.is_some();

        let mut warnings = Vec::new();
        if !ssh_agent_available {
            warnings.push(
                "No SSH agent socket found. Key-based authentication may fail. \
                 Try running `eval $(ssh-agent)` and `ssh-add` in a terminal, or ensure \
                 your SSH agent is started at login."
                    .to_string(),
            );
        }

        Ok(EnvStatus {
            ssh_agent_available,
            ssh_auth_sock,
            kerberos_available,
            krb5_ccname,
            warnings,
        })
    })
    .await
}
