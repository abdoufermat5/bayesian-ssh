//! Argv builders for `ssh`: quoting, host-key options, jump hosts and the
//! exec, shell, forward and dynamic-proxy command lines.

//! Subprocess transport — shells out to `ssh`/`scp`/`sftp`.
//!
//! This is the existing behavior extracted behind the `SshTransport` trait.

use crate::config::HostKeyPolicy;
use crate::models::Connection;
use crate::services::auth::SSH_AUTH_SOCK;
use std::path::{Path, PathBuf};
use tokio::process::Command as TokioCommand;

use super::SubprocessTransport;

mod forward;
mod shell;

/// POSIX single-quote a value for interpolation into a shell command line
/// (`sh -c`). `ssh -o ProxyCommand=...` runs its value through the shell, so
/// any unquoted user-controlled string (bastion host, key path, …) is a
/// command-injection vector. Single quotes make the value opaque to the
/// shell; embedded `'` is escaped as `'"'"'`.
pub(crate) fn shell_quote(value: &str) -> String {
    if value.is_empty() {
        return "''".to_string();
    }
    if !value.contains([
        '\'', '\\', ' ', '\t', '\n', '"', '$', '`', ';', '&', '|', '<', '>', '(', ')', '*', '?',
        '[', ']', '{', '}', '!', '#', '~',
    ]) {
        return value.to_string();
    }
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}

/// Quote a value for a `ProxyCommand`: ssh first performs `%` token
/// expansion, then hands the string to `sh -c`, so literal `%` must be
/// doubled on top of the shell quoting.
fn proxy_quote(value: &str) -> String {
    shell_quote(value).replace('%', "%%")
}

/// Agent and CI shells often export `TERM=dumb`. Some Kerberos bastions then
/// refuse the session with a misleading "add -t" message even when `-tt` was
/// sent. Give `ssh` a real terminal type whenever ours is missing or dumb.
///
/// `agent` is the configured ssh-agent socket (`auth.agent_socket`); when set it
/// replaces the inherited `SSH_AUTH_SOCK`.
/// Prepare a spawned `ssh`/`scp`/`sftp` command, plus extra environment
/// variables (for example the stored-credential askpass bridge). Extra vars
/// are applied last.
pub(super) fn prepare_ssh_command_with_env(
    program: &str,
    agent: Option<&Path>,
    extra_env: &[(String, String)],
) -> TokioCommand {
    let mut cmd = TokioCommand::new(program);
    if let Some(sock) = agent {
        cmd.env(SSH_AUTH_SOCK, sock);
    }
    for (key, value) in extra_env {
        cmd.env(key, value);
    }
    let bad_term = match std::env::var_os("TERM") {
        None => true,
        Some(t) if t.is_empty() => true,
        Some(t) => t.eq_ignore_ascii_case("dumb"),
    };
    if bad_term {
        cmd.env("TERM", "xterm-256color");
    }
    cmd
}

/// Map the config policy (`strict` | `accept-new` | `off`, plus the OpenSSH
/// `yes`/`no` aliases) onto a value the OpenSSH client accepts. `strict` is
/// not an OpenSSH keyword — passing it verbatim makes `ssh` abort with
/// "unsupported option". An unrecognised value fails closed to `yes`.
pub(crate) fn ssh_strict_host_key_value(policy: &str) -> &'static str {
    match HostKeyPolicy::from_config(policy) {
        HostKeyPolicy::Strict => "yes",
        HostKeyPolicy::AcceptNew => "accept-new",
        HostKeyPolicy::Off => "no",
    }
}

/// Extra `ssh` switches for the jump-host hop (`ProxyCommand`).
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct HopOptions {
    /// Never prompt on the hop: a broken bastion login fails instead of waiting for input.
    pub non_interactive: bool,
    pub connect_timeout_secs: Option<u64>,
}

/// Build the `ProxyCommand=` value for a classic jump host.
///
/// `leading_opts` are inserted right after `ssh` (e.g. TTY flags). `hop`
/// carries the non-interactive switches. Every connection field is quoted, the
/// bastion destination follows `--` so a value starting with `-` cannot become
/// an option, and the target is only passed as `%h` when it is shell-inert:
/// OpenSSH < 9.6 substitutes `%h` into the shell command unquoted.
pub(crate) fn jump_proxy_command(
    conn: &Connection,
    leading_opts: &str,
    shkc: &str,
    hop: &HopOptions,
) -> String {
    let bastion = conn.bastion.as_deref().unwrap_or_default();
    if let Some(cloud) = crate::services::transport::cloud::CloudTransport::parse(bastion) {
        return cloud.proxy_command(&conn.host, conn.port);
    }
    let bu = conn.bastion_user.as_deref().unwrap_or(&conn.user);
    let key_flag = conn
        .key_path
        .as_deref()
        .map(|k| format!(" -i {}", proxy_quote(k)))
        .unwrap_or_default();
    let mut hop_flags = String::new();
    if hop.non_interactive {
        hop_flags.push_str(" -o BatchMode=yes");
    }
    if let Some(secs) = hop.connect_timeout_secs {
        hop_flags.push_str(&format!(" -o ConnectTimeout={secs}"));
    }
    let target = if shell_quote(&conn.host) == conn.host {
        "%h:%p".to_string()
    } else if conn.host.contains(':') {
        proxy_quote(&format!("[{}]:{}", conn.host, conn.port))
    } else {
        proxy_quote(&format!("{}:{}", conn.host, conn.port))
    };
    format!(
        "ssh{leading_opts}{hop_flags}{key_flag} -o StrictHostKeyChecking={} -W {target} -- {}@{}",
        ssh_strict_host_key_value(shkc),
        proxy_quote(bu),
        proxy_quote(bastion)
    )
}

/// Insert `-o NumberOfPasswordPrompts=1` before `--` when stored-password
/// askpass is answering prompts. No-op when the option is already present.
pub(crate) fn apply_single_password_prompt(argv: &mut Vec<String>, allow_password: bool) {
    crate::services::credentials::add_single_password_prompt(argv, allow_password);
}

/// Switches for a shell-style (PTY) connection driven by an agent run.
#[derive(Debug, Default, Clone, Copy)]
pub struct ShellExtras {
    /// Never prompt on any hop; no agent or port forwarding.
    pub non_interactive: bool,
    pub connect_timeout_secs: Option<u64>,
}

/// Extra `ssh` switches for [`SshTransport::exec_limited`].
#[derive(Debug, Default, Clone)]
pub(crate) struct ArgvExtras {
    /// `BatchMode=yes`, no agent/X11/port forwarding.
    pub non_interactive: bool,
    pub connect_timeout_secs: Option<u64>,
    /// Private key and certificate files to authenticate with (and nothing else).
    pub cert: Option<(PathBuf, PathBuf)>,
    /// Directory for `ControlMaster` sockets (run-scoped SSH connection sharing).
    pub control_dir: Option<PathBuf>,
}

impl SubprocessTransport {
    /// Build the argv for a non-interactive exec call.
    ///
    /// NOTE: this is used for direct connections and classic jump-host
    /// bastions only.  Interactive bastions (kerberos + bastion) cannot
    /// pass a remote command via the argv — use `run_interactive_exec`
    /// instead.
    #[cfg(test)]
    pub(crate) fn build_exec_argv(conn: &Connection, command: &str, shkc: &str) -> Vec<String> {
        Self::build_exec_argv_with(conn, command, shkc, &ArgvExtras::default())
    }

    /// [`Self::build_exec_argv`] plus the AI/limited-exec switches: `BatchMode`,
    /// `ConnectTimeout`, no forwarding, and a certificate identity.
    #[cfg(test)]
    pub(crate) fn build_exec_argv_with(
        conn: &Connection,
        command: &str,
        shkc: &str,
        extras: &ArgvExtras,
    ) -> Vec<String> {
        Self::build_exec_argv_with_auth(conn, command, shkc, extras, false)
    }

    /// Like [`Self::build_exec_argv_with`], with `allow_password` permitting
    /// OpenSSH's askpass bridge to answer one password prompt instead of
    /// setting `BatchMode=yes` (which disables SSH_ASKPASS).
    pub(crate) fn build_exec_argv_with_auth(
        conn: &Connection,
        command: &str,
        shkc: &str,
        extras: &ArgvExtras,
        allow_password: bool,
    ) -> Vec<String> {
        let mut argv: Vec<String> = vec!["ssh".into()];
        // Non-interactive: no remote PTY. A forced TTY makes ssh print
        // "Connection to <host> closed." and merges remote stderr into stdout.
        argv.push("-T".into());
        if allow_password {
            // Answer a single password prompt through SSH_ASKPASS; never retry
            // a rejected stored password over and over.
            argv.push("-o".into());
            argv.push("NumberOfPasswordPrompts=1".into());
        }
        if extras.non_interactive {
            // An agent run must not hand the user's agent or ports to the host.
            argv.push("-a".into());
            argv.push("-x".into());
            argv.push("-o".into());
            argv.push("ClearAllForwardings=yes".into());
            if !allow_password {
                // Never prompt for a password, passphrase or host key.
                argv.push("-o".into());
                argv.push("BatchMode=yes".into());
            }
        }
        if let Some(secs) = extras.connect_timeout_secs {
            argv.push("-o".into());
            argv.push(format!("ConnectTimeout={secs}"));
        }
        if conn.use_kerberos {
            if extras.non_interactive {
                // A ticket may prove who we are; it must not be forwarded to the host.
                argv.push("-o".into());
                argv.push("GSSAPIAuthentication=yes".into());
                argv.push("-o".into());
                argv.push("GSSAPIDelegateCredentials=no".into());
            } else {
                argv.push("-K".into());
            }
        }
        if let Some((key, cert)) = &extras.cert {
            // Only the per-command certificate: no other identity may be offered.
            argv.push("-o".into());
            argv.push("IdentitiesOnly=yes".into());
            argv.push("-i".into());
            argv.push(key.to_string_lossy().into_owned());
            argv.push("-o".into());
            argv.push(format!("CertificateFile={}", cert.to_string_lossy()));
        } else if let Some(key) = &conn.key_path {
            argv.push("-i".into());
            argv.push(key.clone());
        }
        // One ssh connection per run: a bastion handshake is paid once, not per call.
        // Not with a certificate: every certified call is a different identity.
        if extras.non_interactive
            && extras.cert.is_none()
            && let Some(dir) = &extras.control_dir
        {
            argv.push("-o".into());
            argv.push("ControlMaster=auto".into());
            argv.push("-o".into());
            argv.push(format!("ControlPath={}", dir.join("%C").to_string_lossy()));
            argv.push("-o".into());
            argv.push("ControlPersist=60".into());
        }
        argv.push("-o".into());
        argv.push(format!(
            "StrictHostKeyChecking={}",
            ssh_strict_host_key_value(shkc)
        ));

        if conn.bastion.is_some() {
            let hop = HopOptions {
                non_interactive: extras.non_interactive && !allow_password,
                connect_timeout_secs: extras.connect_timeout_secs,
            };
            argv.push("-o".into());
            let hop_leading = if allow_password {
                " -T -o NumberOfPasswordPrompts=1"
            } else {
                " -T"
            };
            argv.push(format!(
                "ProxyCommand={}",
                jump_proxy_command(conn, hop_leading, shkc, &hop)
            ));
        }
        argv.push("-p".into());
        argv.push(conn.port.to_string());
        // `--` so a user/host beginning with `-` cannot be parsed as an option.
        argv.push("--".into());
        argv.push(format!("{}@{}", conn.user, conn.host));
        argv.push(command.to_string());
        argv
    }
}
