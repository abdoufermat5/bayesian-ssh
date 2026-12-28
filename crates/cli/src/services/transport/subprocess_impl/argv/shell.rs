//! Shell (PTY) and port-forwarding argv builders for [`SubprocessTransport`].

use super::super::SubprocessTransport;
use super::forward::{format_forward_host, format_remote_forward_spec, push_forward_bastion_args};
use super::{
    HopOptions, ShellExtras, apply_single_password_prompt, jump_proxy_command,
    ssh_strict_host_key_value,
};
use crate::config::HostKeyPolicy;
use crate::models::Connection;

impl SubprocessTransport {
    /// Build the argv for an interactive shell session.
    ///
    /// When Kerberos + bastion are both active the bastion is an *interactive*
    /// bastion: we SSH into it and pass `target_user@target` as argument.
    /// Without Kerberos the bastion is a classic jump host using ProxyCommand
    /// with forced TTY.
    ///
    /// `policy` is applied to the bastion hop. The target's host-key prompt is
    /// left to the user's ssh configuration (OpenSSH default: interactive
    /// `ask` prompt in the terminal); CLI paths that must enforce the policy
    /// on the target call `build_shell_argv_with_shkc` with enforcement on.
    pub fn build_shell_argv(conn: &Connection, policy: HostKeyPolicy) -> Vec<String> {
        Self::build_shell_argv_with_shkc(conn, policy, false)
    }

    /// `enforce_target_shkc`: also pass the policy for the target connection
    /// (CLI paths honour `transport.strict_host_key_checking`).
    pub(super) fn build_shell_argv_with_shkc(
        conn: &Connection,
        policy: HostKeyPolicy,
        enforce_target_shkc: bool,
    ) -> Vec<String> {
        Self::build_shell_argv_ext(conn, policy, enforce_target_shkc, &ShellExtras::default())
    }

    /// Shell-style argv with agent switches: `extras.non_interactive` keeps the PTY
    /// (an interactive bastion needs one) but never prompts on any hop, never forwards
    /// the agent, and does not delegate the Kerberos ticket.
    pub(in crate::services::transport::subprocess_impl) fn build_shell_argv_ext(
        conn: &Connection,
        policy: HostKeyPolicy,
        enforce_target_shkc: bool,
        extras: &ShellExtras,
    ) -> Vec<String> {
        Self::build_shell_argv_ext_auth(conn, policy, enforce_target_shkc, extras, false)
    }

    /// Like [`Self::build_shell_argv_ext`], with `allow_password` letting the
    /// stored-credential askpass bridge work in otherwise non-interactive runs.
    pub fn build_shell_argv_ext_auth(
        conn: &Connection,
        policy: HostKeyPolicy,
        enforce_target_shkc: bool,
        extras: &ShellExtras,
        allow_password: bool,
    ) -> Vec<String> {
        let mut argv: Vec<String> = vec!["ssh".into()];
        // Force remote TTY allocation even when stdin is not a terminal (e.g. GUI background process)
        argv.push("-tt".into());
        argv.push("-o".into());
        argv.push("RequestTTY=force".into());
        // Kerberos + bastion is an interactive bastion: it SSHs to the target as
        // the user, so the agent hop must carry the same credentials a human
        // session uses (`-A` when opted in, TGT delegation for GSSAPI targets).
        let interactive_bastion = conn.use_kerberos && conn.bastion.is_some();
        if allow_password {
            // One askpass-answered password attempt, never a retry loop.
            argv.push("-o".into());
            argv.push("NumberOfPasswordPrompts=1".into());
        }
        if extras.non_interactive {
            if interactive_bastion && conn.forward_agent {
                argv.push("-A".into());
            } else {
                // Direct/jump-host agent runs must not hand the user's agent to the host.
                argv.push("-a".into());
                argv.push("-o".into());
                argv.push("ClearAllForwardings=yes".into());
            }
            argv.push("-x".into());
            if !allow_password {
                // Fail instead of waiting for a password/OTP prompt.
                argv.push("-o".into());
                argv.push("BatchMode=yes".into());
            }
            if let Some(secs) = extras.connect_timeout_secs {
                argv.push("-o".into());
                argv.push(format!("ConnectTimeout={secs}"));
            }
        } else if conn.forward_agent {
            // `-A` hands the local agent to the remote host: only when this
            // connection opted in. `-K` (Kerberos TGT delegation) follows
            // `use_kerberos` on its own.
            argv.push("-A".into());
        }
        if conn.use_kerberos {
            if extras.non_interactive {
                argv.push("-o".into());
                argv.push("GSSAPIAuthentication=yes".into());
                argv.push("-o".into());
                // Through an interactive bastion the *target* authenticates with
                // the delegated TGT; without it the bastion gets "Permission denied
                // (gssapi-with-mic)". Direct Kerberos logins must not delegate.
                if interactive_bastion {
                    argv.push("GSSAPIDelegateCredentials=yes".into());
                } else {
                    argv.push("GSSAPIDelegateCredentials=no".into());
                }
            } else {
                argv.push("-K".into());
            }
        }
        if let Some(key) = &conn.key_path {
            argv.push("-i".into());
            argv.push(key.clone());
        }
        if enforce_target_shkc {
            argv.push("-o".into());
            argv.push(format!(
                "StrictHostKeyChecking={}",
                ssh_strict_host_key_value(policy.as_str())
            ));
        }

        if let Some(bastion) = &conn.bastion {
            let bu = conn.bastion_user.as_deref().unwrap_or(&conn.user);
            if conn.use_kerberos {
                // Interactive bastion: connect to bastion, pass target as argument.
                let (bastion_host, bastion_port) = crate::models::split_bastion(bastion);
                if let Some(port) = bastion_port {
                    argv.push("-p".into());
                    argv.push(port.to_string());
                }
                argv.push("--".into());
                argv.push(format!("{bu}@{bastion_host}"));
                argv.push(format!("{}@{}", conn.user, conn.host));
            } else {
                // ProxyCommand with forced TTY allocation on the bastion connection
                let hop = HopOptions {
                    non_interactive: extras.non_interactive && !allow_password,
                    connect_timeout_secs: extras.connect_timeout_secs,
                };
                argv.push("-o".into());
                let hop_leading = if allow_password {
                    " -tt -o RequestTTY=force -o NumberOfPasswordPrompts=1"
                } else {
                    " -tt -o RequestTTY=force"
                };
                argv.push(format!(
                    "ProxyCommand={}",
                    jump_proxy_command(conn, hop_leading, policy.as_str(), &hop)
                ));
                argv.push("-p".into());
                argv.push(conn.port.to_string());
                argv.push("--".into());
                argv.push(format!("{}@{}", conn.user, conn.host));
            }
        } else {
            argv.push("-p".into());
            argv.push(conn.port.to_string());
            argv.push("--".into());
            argv.push(format!("{}@{}", conn.user, conn.host));
        }
        argv
    }

    /// Build the argv for a local port-forward session (`ssh -L -N`).
    pub(crate) fn build_forward_argv(
        conn: &Connection,
        bind_host: &str,
        bind_port: u16,
        remote_host: &str,
        remote_port: u16,
        shkc: &str,
        allow_password: bool,
    ) -> Vec<String> {
        let mut argv: Vec<String> = vec!["ssh".into()];
        if conn.use_kerberos {
            argv.push("-K".into());
        }
        if let Some(key) = &conn.key_path {
            argv.push("-i".into());
            argv.push(key.clone());
        }
        argv.push("-o".into());
        argv.push(format!(
            "StrictHostKeyChecking={}",
            ssh_strict_host_key_value(shkc)
        ));
        argv.push("-o".into());
        argv.push("ExitOnForwardFailure=yes".into());
        push_forward_bastion_args(&mut argv, conn, shkc, allow_password);
        argv.push("-p".into());
        argv.push(conn.port.to_string());
        argv.push("-L".into());
        argv.push(format!(
            "{}:{}:{}:{}",
            format_forward_host(bind_host),
            bind_port,
            format_forward_host(remote_host),
            remote_port
        ));
        argv.push("-N".into());
        argv.push("--".into());
        argv.push(format!("{}@{}", conn.user, conn.host));
        apply_single_password_prompt(&mut argv, allow_password);
        argv
    }

    /// Build the argv for a remote port-forward session
    /// (`ssh -N -o ExitOnForwardFailure=yes -R [bind:]remote_port:local_host:local_port`).
    pub(crate) fn build_remote_forward_argv(
        conn: &Connection,
        remote_bind_host: &str,
        remote_bind_port: u16,
        local_host: &str,
        local_port: u16,
        shkc: &str,
        allow_password: bool,
    ) -> Vec<String> {
        let mut argv: Vec<String> = vec!["ssh".into()];
        if conn.use_kerberos {
            argv.push("-K".into());
        }
        if let Some(key) = &conn.key_path {
            argv.push("-i".into());
            argv.push(key.clone());
        }
        argv.push("-o".into());
        argv.push(format!(
            "StrictHostKeyChecking={}",
            ssh_strict_host_key_value(shkc)
        ));
        argv.push("-o".into());
        argv.push("ExitOnForwardFailure=yes".into());
        push_forward_bastion_args(&mut argv, conn, shkc, allow_password);
        argv.push("-p".into());
        argv.push(conn.port.to_string());
        argv.push("-R".into());
        argv.push(format_remote_forward_spec(
            remote_bind_host,
            remote_bind_port,
            local_host,
            local_port,
        ));
        argv.push("-N".into());
        argv.push("--".into());
        argv.push(format!("{}@{}", conn.user, conn.host));
        apply_single_password_prompt(&mut argv, allow_password);
        argv
    }

    /// Build the argv for a SOCKS5 dynamic proxy session (`ssh -D -N`).
    pub(crate) fn build_dynamic_argv(
        conn: &Connection,
        bind_host: &str,
        bind_port: u16,
        shkc: &str,
        allow_password: bool,
    ) -> Vec<String> {
        let mut argv: Vec<String> = vec!["ssh".into()];
        if conn.use_kerberos {
            argv.push("-K".into());
        }
        if let Some(key) = &conn.key_path {
            argv.push("-i".into());
            argv.push(key.clone());
        }
        argv.push("-o".into());
        argv.push(format!(
            "StrictHostKeyChecking={}",
            ssh_strict_host_key_value(shkc)
        ));
        argv.push("-o".into());
        argv.push("ExitOnForwardFailure=yes".into());
        push_forward_bastion_args(&mut argv, conn, shkc, allow_password);
        argv.push("-p".into());
        argv.push(conn.port.to_string());
        argv.push("-D".into());
        // Use bind_host:port form only when bind_host is not loopback.
        if bind_host == "127.0.0.1" || bind_host == "localhost" {
            argv.push(format!("{bind_port}"));
        } else {
            argv.push(format!("{}:{bind_port}", format_forward_host(bind_host)));
        }
        argv.push("-N".into());
        argv.push("--".into());
        argv.push(format!("{}@{}", conn.user, conn.host));
        apply_single_password_prompt(&mut argv, allow_password);
        argv
    }
}
