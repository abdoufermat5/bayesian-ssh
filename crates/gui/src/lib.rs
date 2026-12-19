mod agent_socket;
mod commands;
mod kerberos;
mod tray;
mod updater;

use bayesian_ssh::services::agent;
use commands::{
    PtyState, UploadState, ack_pty, add_connection, add_key_to_agent, attach_pty_output,
    cancel_upload, check_popout_main_overlap, claim_popout_session, close_all_ptys, close_pty,
    complete_onboarding, count_active_sessions, create_environment, detach_pty,
    dock_popout_session, edit_connection, focus_terminal_window, force_quit_app, get_active_env,
    get_agent_status, get_connections, get_history, get_stats, get_workspace_info,
    import_ssh_config, list_detached_sessions, list_environments, list_popout_sessions,
    load_desktop_settings, needs_onboarding, open_terminal_window, pick_key_file,
    pick_ssh_config_file, pick_upload_files, pick_upload_folder, quit_app, read_clipboard_text,
    read_primary_selection, reattach_pty, redraw_pty, remove_connection, remove_environment,
    resize_pty, save_desktop_settings, save_workspace_config, seal_session_ui, set_active_env,
    spawn_pty, start_agent, start_upload, write_clipboard_text, write_pty,
};
use kerberos::{acquire_kerberos_ticket, get_kerberos_status, renew_kerberos_ticket};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tauri::{DragDropEvent, Manager, WebviewEvent, WindowEvent};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(all(unix, not(mobile)))]
    init_shell_env();
    agent_socket::init_from_env();

    let mut context = tauri::generate_context!();
    let mut builder = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }));
    if let Some(plugin) = updater::plugin(&mut context) {
        builder = builder.plugin(plugin);
    }

    builder
        .manage(PtyState {
            sessions: Arc::new(Mutex::new(HashMap::new())),
        })
        .manage(UploadState::default())
        .manage(commands::AllowedPaths::default())
        .manage(commands::TeamsState::default())
        .manage(commands::TunnelRegistry::default())
        .setup(|app| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.set_background_color(Some(tauri::window::Color(9, 9, 11, 255)));
            }
            tray::setup_tray(app.handle())?;
            commands::ai::start(app.handle());
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            match event {
                WindowEvent::CloseRequested { api, .. } => {
                    api.prevent_close();
                    let _ = window.hide();
                }
                WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) => {
                    let allowed = window.state::<commands::AllowedPaths>();
                    for path in paths {
                        allowed.allow_upload_path(path);
                    }
                }
                _ => {}
            }
        })
        .on_webview_event(|webview, event| {
            if webview.label() != "main" {
                return;
            }
            if let WebviewEvent::DragDrop(DragDropEvent::Drop { paths, .. }) = event {
                let allowed = webview.state::<commands::AllowedPaths>();
                for path in paths {
                    allowed.allow_upload_path(path);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_active_env,
            set_active_env,
            list_environments,
            create_environment,
            remove_environment,
            get_connections,
            add_connection,
            edit_connection,
            remove_connection,
            commands::confirm_connection_change,
            get_stats,
            get_history,
            pick_key_file,
            spawn_pty,
            write_pty,
            resize_pty,
            seal_session_ui,
            detach_pty,
            list_detached_sessions,
            list_popout_sessions,
            reattach_pty,
            claim_popout_session,
            attach_pty_output,
            dock_popout_session,
            check_popout_main_overlap,
            focus_terminal_window,
            open_terminal_window,
            ack_pty,
            redraw_pty,
            read_primary_selection,
            read_clipboard_text,
            write_clipboard_text,
            count_active_sessions,
            close_pty,
            close_all_ptys,
            get_agent_status,
            start_agent,
            add_key_to_agent,
            get_kerberos_status,
            renew_kerberos_ticket,
            acquire_kerberos_ticket,
            load_desktop_settings,
            save_desktop_settings,
            get_workspace_info,
            save_workspace_config,
            needs_onboarding,
            complete_onboarding,
            import_ssh_config,
            pick_ssh_config_file,
            quit_app,
            force_quit_app,
            commands::list_ssh_keys,
            commands::check_env_cert_expiry,
            commands::generate_ssh_key,
            commands::copy_ssh_key_to_target,
            commands::run_security_audit,
            commands::save_backup_file,
            commands::pick_backup_file,
            commands::save_remote_file,
            commands::export_connections_payload,
            commands::import_connections_payload,
            commands::fix_security_permissions,
            commands::run_batch_command,
            commands::get_app_version,
            commands::list_remote_directory,
            commands::download_remote_file,
            commands::create_remote_directory,
            commands::rename_remote_entry,
            commands::delete_remote_entry,
            pick_upload_files,
            pick_upload_folder,
            start_upload,
            cancel_upload,
            tray::refresh_tray_menu,
            tray::send_desktop_notification,
            commands::get_env_status,
            commands::list_sources,
            commands::add_source,
            commands::remove_source,
            commands::sync_source,
            commands::list_workspaces,
            commands::save_workspace,
            commands::delete_workspace,
            commands::read_recording,
            commands::search_session_text,
            commands::list_snippets,
            commands::save_snippet,
            commands::delete_snippet,
            commands::render_snippet_preview,
            commands::record_snippet_use,
            updater::check_update,
            updater::install_update,
            updater::update_managed_by,
            commands::predict_connections,
            commands::explain_connection_rank,
            commands::teams_status,
            commands::teams_init,
            commands::teams_request_email_code,
            commands::teams_unlock,
            commands::teams_lock,
            commands::teams_create,
            commands::teams_sync,
            commands::teams_share,
            commands::teams_unshare,
            commands::teams_invite,
            commands::teams_join,
            commands::teams_pending,
            commands::teams_grant,
            commands::teams_members,
            commands::teams_invites,
            commands::teams_uninvite,
            commands::teams_billing,
            commands::teams_billing_checkout,
            commands::teams_billing_portal,
            commands::teams_orgs,
            commands::teams_org,
            commands::teams_org_create,
            commands::teams_org_add_owner,
            commands::teams_org_remove_owner,
            commands::teams_org_billing,
            commands::teams_org_billing_checkout,
            commands::teams_org_billing_portal,
            commands::teams_remove,
            commands::teams_audit,
            commands::teams_attention,
            commands::teams_remove_preview,
            commands::credentials_vault_status,
            commands::credentials_unlock,
            commands::credentials_lock,
            commands::credentials_list,
            commands::credentials_set,
            commands::credentials_forget,
            commands::ai::api::ai_list_runs,
            commands::ai::api::ai_run_events,
            commands::ai::api::ai_decide,
            commands::ai::api::ai_stop,
            commands::ai::api::ai_stop_all,
            commands::ai::api::ai_resume,
            commands::ai::api::ai_revoke_grant,
            commands::ai::api::ai_list_handoffs,
            commands::ai::api::ai_dismiss_handoff,
            commands::ai::api::ai_settings,
            commands::ai::api::ai_save_global_settings,
            commands::ai::api::ai_save_policy,
            commands::ai::api::ai_delete_policy,
            commands::ai::api::ai_install_client,
            commands::ai::api::ai_reports,
            commands::ai::api::ai_report,
            commands::ai::api::ai_report_export,
            commands::ai::api::ai_report_view_html,
            commands::ai::api::ai_open_path,
            commands::ai::api::ai_reveal_path,
            commands::ai::api::ai_storage,
            commands::ai::api::ai_prune_plan,
            commands::ai::api::ai_prune,
            commands::ai::api::ai_pick_archive_dir,
            commands::tunnels::list_tunnels,
            commands::tunnels::save_tunnel,
            commands::tunnels::delete_tunnel,
            commands::tunnels::start_tunnel,
            commands::tunnels::stop_tunnel,
            commands::tunnels::list_active_tunnels
        ])
        .build(context)
        .expect("error while building tauri application")
        .run(|app_handle, event| {
            if let tauri::RunEvent::Exit = event {
                commands::tunnels::stop_all_tunnels(app_handle);
            }
        });
}

/// Import the login shell's environment (PATH, ssh-agent, Kerberos, display).
///
/// Writes the process environment, so it must run before any other thread
/// exists: `run` calls it first, before building the Tauri app.
#[cfg(all(unix, not(mobile)))]
fn init_shell_env() {
    // ── Strategy 1: read systemd user environment (covers PATH, DBUS, DISPLAY …) ──
    if let Ok(output) = std::process::Command::new("systemctl")
        .args(["--user", "show-environment"])
        .output()
        && output.status.success()
    {
        apply_env_vars(&String::from_utf8_lossy(&output.stdout));
    }

    // ── Strategy 2: login-shell env (covers NVM, pyenv, .profile exports …) ──
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".to_string());
    if let Ok(output) = std::process::Command::new(&shell)
        .args(["-l", "-c", "env"])
        .output()
        && output.status.success()
    {
        apply_env_vars(&String::from_utf8_lossy(&output.stdout));
    }

    // ── Verify inherited SSH_AUTH_SOCK ──
    if let Ok(sock) = std::env::var("SSH_AUTH_SOCK")
        && !agent::is_valid_socket(&sock)
    {
        // SAFETY: startup only: `run` calls `init_shell_env` before Tauri or anything
        // else starts a thread, so nothing can read the environment concurrently.
        unsafe { std::env::remove_var("SSH_AUTH_SOCK") };
    }

    // ── Strategy 3: probe for an SSH agent socket if none is set ──
    if std::env::var("SSH_AUTH_SOCK").is_err()
        && let Some(sock) = agent::find_ssh_agent_socket()
    {
        // SAFETY: startup only: `run` calls `init_shell_env` before Tauri or anything
        // else starts a thread, so nothing can read the environment concurrently.
        unsafe { std::env::set_var("SSH_AUTH_SOCK", &sock) };
        // Also propagate into the systemd user session for child processes
        let _ = std::process::Command::new("systemctl")
            .args([
                "--user",
                "set-environment",
                &format!("SSH_AUTH_SOCK={sock}"),
            ])
            .output();
    }
}

/// Parse `KEY=VALUE` lines (from `env` or `systemctl show-environment`) and
/// selectively set the ones that SSH / Kerberos / PATH need.
///
/// Called only from [`init_shell_env`], so the same single-thread rule applies.
#[cfg(all(unix, not(mobile)))]
fn apply_env_vars(text: &str) {
    const KEYS: &[&str] = &[
        "SSH_AUTH_SOCK",
        "SSH_AGENT_PID",
        "KRB5CCNAME",
        "KRB5_CONFIG",
        "KRB5KEYTAB",
        "PATH",
        "USER",
        "LOGNAME",
        "HOME",
        "SHELL",
        "DBUS_SESSION_BUS_ADDRESS",
        "XDG_RUNTIME_DIR",
        "DISPLAY",
        "WAYLAND_DISPLAY",
    ];
    for line in text.lines() {
        if let Some(pos) = line.find('=') {
            let key = &line[..pos];
            let val = &line[pos + 1..];
            if KEYS.contains(&key) {
                // Don't downgrade an already-good SSH_AUTH_SOCK from the
                // socket we found in Strategy 3.
                if key == "SSH_AUTH_SOCK"
                    && std::env::var("SSH_AUTH_SOCK")
                        .as_deref()
                        .map(agent::is_valid_socket)
                        .unwrap_or(false)
                {
                    continue;
                }
                // SAFETY: startup only: `run` calls `init_shell_env` before Tauri or anything
                // else starts a thread, so nothing can read the environment concurrently.
                unsafe { std::env::set_var(key, val) };
            }
        }
    }
}
