//! Remote directory listing argv construction, output parsing, and entry point.

use super::interactive::{run_interactive_ls, strip_ansi};
use super::{
    OP_TIMEOUT, RemoteFileEntry, gui_askpass_env, quote_remote_path, resolve_connection,
    run_command_with_timeout, validate_remote_path,
};
use crate::config::AppConfig;
use crate::models::Connection;
use crate::services::auth::SSH_AUTH_SOCK;
use crate::services::credentials::add_single_password_prompt;
use crate::services::transport::subprocess_impl::{
    HopOptions, jump_proxy_command, ssh_strict_host_key_value,
};
use std::process::{Command, Output};

/// Build the SSH argv for listing a remote directory.
/// Returns the argv and a bool indicating whether this is an interactive
/// bastion session (kerberos + bastion) that needs stdin/stdout piping.
pub(super) fn build_ls_argv(
    conn: &Connection,
    path: &str,
    shkc: &str,
    allow_password: bool,
) -> (Vec<String>, bool) {
    let is_interactive_bastion = conn.use_kerberos && conn.bastion.is_some();

    let mut argv: Vec<String> = vec!["ssh".into()];

    if conn.forward_agent {
        // `-A` hands the local agent to the remote host; opt-in per
        // connection, and reset by a team sync that changes the route.
        argv.push("-A".into());
    }
    if conn.use_kerberos {
        argv.push("-K".into());
    }
    if let Some(ref key_path) = conn.key_path {
        argv.push("-i".into());
        argv.push(key_path.clone());
    }
    argv.push("-o".into());
    argv.push(format!(
        "StrictHostKeyChecking={}",
        ssh_strict_host_key_value(shkc)
    ));
    argv.push("-o".into());
    argv.push("ConnectTimeout=15".into());

    if let Some(bastion) = &conn.bastion {
        let bu = conn.bastion_user.as_deref().unwrap_or(&conn.user);
        if conn.use_kerberos {
            // Interactive bastion: SSH into the bastion and pass target as argument.
            // No remote command in argv — we send it via stdin. The bastion
            // port is only pinned when the stored value carries one.
            let (bastion_host, bastion_port) = crate::models::split_bastion(bastion);
            argv.push("-tt".into());
            if let Some(port) = bastion_port {
                argv.push("-p".into());
                argv.push(port.to_string());
            }
            argv.push("--".into());
            argv.push(format!("{bu}@{bastion_host}"));
            argv.push(format!("{}@{}", conn.user, conn.host));
        } else {
            // Classic jump host via ProxyCommand (shell-quoted: the value is
            // executed through `sh -c`, so unquoted connection fields would
            // be a command-injection vector).
            argv.push("-o".into());
            let hop = HopOptions {
                non_interactive: !allow_password,
                connect_timeout_secs: Some(15),
            };
            let hop_leading = if allow_password {
                " -o NumberOfPasswordPrompts=1"
            } else {
                ""
            };
            argv.push(format!(
                "ProxyCommand={}",
                jump_proxy_command(conn, hop_leading, shkc, &hop)
            ));
            argv.push("-p".into());
            argv.push(conn.port.to_string());
            argv.push("--".into());
            argv.push(format!("{}@{}", conn.user, conn.host));
            // Remote command appended directly for non-interactive bastions and direct connections.
            let ls_cmd = build_ls_command(path);
            argv.push(ls_cmd);
        }
    } else {
        // Direct SSH connection.
        argv.push("-p".into());
        argv.push(conn.port.to_string());
        argv.push("--".into());
        argv.push(format!("{}@{}", conn.user, conn.host));
        let ls_cmd = build_ls_command(path);
        argv.push(ls_cmd);
    }

    if allow_password {
        add_single_password_prompt(&mut argv, true);
    } else if let Some(pos) = argv.iter().position(|arg| arg == "--") {
        argv.splice(pos..pos, ["-o".to_string(), "BatchMode=yes".to_string()]);
    }

    (argv, is_interactive_bastion)
}

/// `command` bypasses shell aliases (interactive bastion shells often alias
/// `ls` to `ls --color=auto`, which colors output on their pty) and
/// `--color=never` overrides `LS_COLORS`/defaults on GNU ls. The fallback
/// covers non-GNU `ls` (BusyBox/BSD), which rejects the GNU-only flags.
pub(super) fn build_ls_command(path: &str) -> String {
    let quoted = quote_remote_path(path);
    format!(
        "LC_ALL=C command ls -la --color=never --time-style=long-iso -- {quoted} 2>/dev/null || LC_ALL=C command ls -la -- {quoted}"
    )
}

pub(super) fn parse_sftp_output(
    output: &Output,
    path: &str,
) -> Result<Vec<RemoteFileEntry>, String> {
    if !output.status.success() {
        let err_msg = String::from_utf8_lossy(&output.stderr);
        return Err(if err_msg.trim().is_empty() {
            "Permission denied, SSH authentication failed, or directory does not exist.".to_string()
        } else {
            err_msg.to_string()
        });
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut entries = Vec::new();

    for raw_line in stdout.lines() {
        let clean = strip_ansi(raw_line);
        let line = clean.trim();
        if line.starts_with("total ") || line.is_empty() {
            continue;
        }

        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 8 {
            continue;
        }

        let permissions = parts[0].to_string();
        let is_dir = permissions.starts_with('d');
        let size = parts[4].parse::<u64>().unwrap_or(0);

        // `--time-style=long-iso`: `YYYY-MM-DD HH:MM name` (name at index 7).
        // Classic format: `Mon DD HH:MM|YYYY name` (name at index 8).
        let (modified, name_parts_start) = if parts[5].contains('-') {
            (format!("{} {}", parts[5], parts[6]), 7)
        } else if parts.len() >= 9 {
            (format!("{} {} {}", parts[5], parts[6], parts[7]), 8)
        } else {
            ("Unknown".to_string(), 7)
        };

        if name_parts_start >= parts.len() {
            continue;
        }

        let mut name = parts[name_parts_start..].join(" ");
        // `ls -l` renders symlinks as `name -> target`; keep only the name so
        // the derived path points at the link itself.
        if permissions.starts_with('l')
            && let Some((link, _target)) = name.split_once(" -> ")
        {
            name = link.to_string();
        }
        if name == "." || name == ".." {
            continue;
        }

        let full_path = if path == "." {
            name.clone()
        } else if path.ends_with('/') {
            format!("{path}{name}")
        } else {
            format!("{path}/{name}")
        };

        entries.push(RemoteFileEntry {
            name,
            path: full_path,
            is_dir,
            size,
            permissions,
            modified,
        });
    }

    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    Ok(entries)
}

pub fn list_remote_directory(
    config: &AppConfig,
    connection_name: &str,
    remote_path: &str,
) -> Result<Vec<RemoteFileEntry>, String> {
    let path = if remote_path.is_empty() {
        "."
    } else {
        validate_remote_path(remote_path, true)?
    };
    let conn = resolve_connection(config, connection_name)?;
    let extra_env = gui_askpass_env(config, &conn)?;
    let allow_password = !extra_env.is_empty();

    let (argv, is_interactive) = build_ls_argv(
        &conn,
        path,
        &config.transport.strict_host_key_checking,
        allow_password,
    );

    let agent = config.auth.agent_socket.as_deref();
    let output = if is_interactive {
        run_interactive_ls(&argv, path, agent, &extra_env)?
    } else {
        let (cmd_name, args) = argv.split_first().ok_or("empty argv")?;
        let mut cmd = Command::new(cmd_name);
        if let Some(sock) = agent {
            cmd.env(SSH_AUTH_SOCK, sock);
        }
        for (key, value) in &extra_env {
            cmd.env(key, value);
        }
        cmd.args(args);
        run_command_with_timeout(&mut cmd, OP_TIMEOUT)?
    };

    parse_sftp_output(&output, path)
}
