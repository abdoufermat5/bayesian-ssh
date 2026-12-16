//! SCP transfer via an interactive bastion (OVH "The Bastion" / `--osh scp`).
//!
//! When the bastion does not support TCP forwarding (no `-J`, no `-W`),
//! file transfers must go through a wrapper script that translates the
//! standard `scp` protocol into the bastion's own command interface.
//!
//! This module:
//! 1. Auto-generates the wrapper script at runtime in the bssh data dir.
//! 2. Exposes `scp_upload` / `scp_download` that shell out to `scp -S <wrapper>`.
//! 3. Supports recursive directory transfers via `scp -r`.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use anyhow::{Context, Result};
use tokio::process::Command as TokioCommand;
use tracing::{debug, info};

use crate::config::AppConfig;
use crate::models::Connection;
use crate::services::auth::SSH_AUTH_SOCK;

/// Template of the interactive-bastion SCP wrapper. `create_bastion_wrapper`
/// substitutes the bastion, its port and the agent flag for each connection.
pub const SCP_WRAPPER_TEMPLATE: &str = r#"#!/bin/sh
# bayesian-ssh SCP wrapper for interactive bastions (auto-generated)
# Translates scp's internal SSH invocation into the bastion --osh scp protocol.
while [ $# -gt 0 ] && ! [ "$1" = "--" ] ; do
    if [ "$1" = "-l" ] ; then
        remoteuser="--user $2"
        shift 2
    elif [ "$1" = "-p" ] ; then
        remoteport="--port $2"
        shift 2
    else
        sshcmdline="$sshcmdline $1"
        shift
    fi
done
host="$2"
scpcmd=$(echo "$3" | sed -e 's/#/##/g;s/ /#/g')
username=$(echo "$remoteuser" | awk '{print $2}')
exec sshAGENT_FLAG -T -KBASTION_PORT "$username"@BASTION_PLACEHOLDER $sshcmdline -- $remoteuser $remoteport --host "$host" --osh scp --scp-cmd "$scpcmd"
"#;

fn bssh_data_dir() -> Result<PathBuf> {
    let base = dirs::data_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join(".local").join("share")))
        .ok_or_else(|| anyhow::anyhow!("cannot determine user data directory"))?;
    Ok(base.join("bayesian-ssh"))
}

/// Ensure the bastion SCP wrapper script exists and return its path.
///
/// The script is written once to `~/.local/share/bayesian-ssh/scp-wrapper.sh`.
/// It is safe to overwrite on every call so updates propagate automatically.
pub fn ensure_scp_wrapper() -> Result<PathBuf> {
    use std::io::Write;

    let data_dir = bssh_data_dir()?;
    crate::config::ensure_secure_dir(&data_dir)
        .with_context(|| format!("create data dir {}", data_dir.display()))?;

    let wrapper = data_dir.join("scp-wrapper.sh");

    let mut tmp = tempfile::NamedTempFile::new_in(&data_dir)
        .with_context(|| format!("create temp scp wrapper in {}", data_dir.display()))?;
    tmp.write_all(SCP_WRAPPER_TEMPLATE.as_bytes())
        .with_context(|| format!("write scp wrapper to {}", wrapper.display()))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(tmp.path(), std::fs::Permissions::from_mode(0o700))
            .with_context(|| format!("chmod 700 {}", wrapper.display()))?;
    }

    tmp.persist(&wrapper)
        .with_context(|| format!("persist scp wrapper to {}", wrapper.display()))?;

    Ok(wrapper)
}

/// Fill the wrapper's placeholders for one connection.
///
/// The bastion hostname is interpolated into a `sh` script — quote it so a
/// malicious hostname cannot inject shell commands. The port is only passed
/// when the stored value has one, so ~/.ssh/config decides otherwise. `-A`
/// (agent forwarding) is added only when the connection opted in.
fn render_bastion_wrapper(template: &str, conn: &Connection) -> String {
    let bastion = conn.bastion.as_deref().unwrap_or_default();
    let (bastion_host, bastion_port) = crate::models::split_bastion(bastion);
    let quoted = crate::services::transport::subprocess_impl::shell_quote(bastion_host);
    let agent_flag = if conn.forward_agent { " -A" } else { "" };
    let port_flag = bastion_port
        .map(|port| format!(" -p {port}"))
        .unwrap_or_default();
    template
        .replace("BASTION_PLACEHOLDER", &quoted)
        .replace("AGENT_FLAG", agent_flag)
        .replace("BASTION_PORT", &port_flag)
}

/// Create a unique connection-specific wrapper by substituting the bastion
/// hostname, its port (when the stored value carries one) and whether the agent
/// may be forwarded.
///
/// Returns a [`tempfile::TempPath`] that removes the script when dropped.
fn create_bastion_wrapper(conn: &Connection) -> Result<tempfile::TempPath> {
    use std::io::Write;

    let bastion = conn.bastion.as_deref().unwrap_or_default();
    let data_dir = bssh_data_dir()?;
    crate::config::ensure_secure_dir(&data_dir)?;

    let safe_name: String = bastion
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();

    let script = render_bastion_wrapper(SCP_WRAPPER_TEMPLATE, conn);

    let mut tmp = tempfile::Builder::new()
        .prefix(&format!("scp-wrapper-{safe_name}-"))
        .suffix(".sh")
        .tempfile_in(&data_dir)?;
    tmp.write_all(script.as_bytes())?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(tmp.path(), std::fs::Permissions::from_mode(0o700))?;
    }

    // Close the write fd before `scp` executes the wrapper (avoids ETXTBSY).
    Ok(tmp.into_temp_path())
}

// ──────────────────────────────────────────────────────────────────────────
// Public API
// ──────────────────────────────────────────────────────────────────────────

/// Upload `local` to `remote_path` on the target behind the bastion.
///
/// `recursive` enables `-r` for directory trees; `agent` is the configured
/// ssh-agent socket (`auth.agent_socket`), passed to scp when set.
pub async fn scp_upload(
    config: &AppConfig,
    conn: &Connection,
    local: &Path,
    remote_path: &str,
    recursive: bool,
    agent: Option<&Path>,
) -> Result<()> {
    let (mut argv, _wrapper_guard) =
        build_scp_argv(conn, local, remote_path, recursive, Direction::Upload)?;
    // The caller owns the terminal (progress bars): silence scp's own meter
    // and capture its diagnostics instead of letting them scribble over it.
    quiet_scp_argv(&mut argv);
    let extra_env = credential_env(config, conn);
    add_single_password_prompt(&mut argv, !extra_env.is_empty());
    run_scp(&argv, true, agent, &extra_env).await
}

/// Download `remote_path` from the target to `local`; `agent` as in [`scp_upload`].
pub async fn scp_download(
    config: &AppConfig,
    conn: &Connection,
    remote_path: &str,
    local: &Path,
    recursive: bool,
    agent: Option<&Path>,
) -> Result<()> {
    let (mut argv, _wrapper_guard) =
        build_scp_argv(conn, local, remote_path, recursive, Direction::Download)?;
    let extra_env = credential_env(config, conn);
    add_single_password_prompt(&mut argv, !extra_env.is_empty());
    run_scp(&argv, false, agent, &extra_env).await
}

fn credential_env(config: &AppConfig, conn: &Connection) -> Vec<(String, String)> {
    match crate::services::credentials::askpass_env(config, conn, std::io::stdin().is_terminal()) {
        Ok(env) => env,
        Err(e) => {
            debug!("Could not prepare stored-credential askpass: {e}");
            Vec::new()
        }
    }
}

fn add_single_password_prompt(argv: &mut Vec<String>, enabled: bool) {
    if !enabled {
        return;
    }
    const OPT: &str = "NumberOfPasswordPrompts=1";
    if argv.iter().any(|a| a == OPT) {
        return;
    }
    let mut insert_at = argv.len();
    if let Some(pos) = argv.iter().position(|a| a == "--") {
        insert_at = pos;
    }
    argv.splice(insert_at..insert_at, ["-o".into(), OPT.into()]);
}

// ──────────────────────────────────────────────────────────────────────────
// Internals
// ──────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy)]
enum Direction {
    Upload,
    Download,
}

fn build_scp_argv(
    conn: &Connection,
    local: &Path,
    remote_path: &str,
    recursive: bool,
    direction: Direction,
) -> Result<(Vec<String>, Option<tempfile::TempPath>)> {
    let mut argv: Vec<String> = vec!["scp".into()];
    let mut wrapper_guard = None;
    let use_legacy_bastion = conn.use_kerberos && conn.bastion.is_some();

    // Legacy SCP protocol (-O) passes the remote path to the remote shell; only
    // enable it for interactive Kerberos bastions that require the wrapper, and
    // POSIX-quote the remote path there to prevent remote shell injection.
    if use_legacy_bastion {
        argv.push("-O".into());
    }

    if recursive {
        argv.push("-r".into());
    }

    let host_spec = if conn.host.contains(':') && !conn.host.starts_with('[') {
        format!("[{}]", conn.host)
    } else {
        conn.host.clone()
    };
    let remote_arg = if use_legacy_bastion {
        crate::services::transport::subprocess_impl::shell_quote(remote_path)
    } else {
        remote_path.to_string()
    };
    let remote_spec = format!("{}@{}:{}", conn.user, host_spec, remote_arg);

    if use_legacy_bastion {
        // Interactive bastion mode — use the wrapper script.
        let wrapper = create_bastion_wrapper(conn)?;
        info!("using SCP bastion wrapper: {}", wrapper.display());
        argv.push("-S".into());
        argv.push(wrapper.to_string_lossy().into_owned());
        wrapper_guard = Some(wrapper);

        // `--`: a local path or user beginning with `-` must not become an option.
        argv.push("--".into());
        match direction {
            Direction::Upload => {
                argv.push(local.to_string_lossy().into_owned());
                argv.push(remote_spec);
            }
            Direction::Download => {
                argv.push(remote_spec);
                argv.push(local.to_string_lossy().into_owned());
            }
        }
    } else if let Some(bastion) = conn.bastion.as_deref() {
        // Standard jump-host mode — use ProxyJump.
        let bu = conn.bastion_user.as_deref().unwrap_or(&conn.user);
        argv.push("-o".into());
        argv.push(format!("ProxyJump={bu}@{bastion}"));

        if let Some(key) = &conn.key_path {
            argv.push("-i".into());
            argv.push(key.clone());
        }
        argv.push("-P".into());
        argv.push(conn.port.to_string());

        argv.push("--".into());
        match direction {
            Direction::Upload => {
                argv.push(local.to_string_lossy().into_owned());
                argv.push(remote_spec);
            }
            Direction::Download => {
                argv.push(remote_spec);
                argv.push(local.to_string_lossy().into_owned());
            }
        }
    } else {
        // Direct connection — plain scp.
        if conn.use_kerberos {
            argv.push("-o".into());
            argv.push("GSSAPIAuthentication=yes".into());
        }
        if let Some(key) = &conn.key_path {
            argv.push("-i".into());
            argv.push(key.clone());
        }
        argv.push("-P".into());
        argv.push(conn.port.to_string());

        argv.push("--".into());
        match direction {
            Direction::Upload => {
                argv.push(local.to_string_lossy().into_owned());
                argv.push(remote_spec);
            }
            Direction::Download => {
                argv.push(remote_spec);
                argv.push(local.to_string_lossy().into_owned());
            }
        }
    }

    debug!("scp argv: {:?}", argv);
    Ok((argv, wrapper_guard))
}

/// Add `-q` (no progress meter, no ssh chatter) right after the program name.
fn quiet_scp_argv(argv: &mut Vec<String>) {
    if !argv.iter().any(|a| a == "-q") {
        argv.insert(1, "-q".into());
    }
}

/// Run scp. When `capture` is set, stdout is discarded and stderr is captured
/// into the returned error instead of being written to the terminal.
async fn run_scp(
    argv: &[String],
    capture: bool,
    agent: Option<&Path>,
    extra_env: &[(String, String)],
) -> Result<()> {
    let (cmd_name, args) = argv.split_first().expect("argv non-empty");
    let command = || {
        let mut cmd = TokioCommand::new(cmd_name);
        if let Some(sock) = agent {
            cmd.env(SSH_AUTH_SOCK, sock);
        }
        for (key, value) in extra_env {
            cmd.env(key, value);
        }
        cmd
    };

    info!("running: {} {}", cmd_name, args.join(" "));

    if capture {
        let output = command()
            .args(args)
            .stdin(Stdio::inherit())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .await
            .context("failed to spawn scp process")?;
        if output.status.success() {
            info!("scp completed successfully");
            return Ok(());
        }
        let code = output.status.code().unwrap_or(-1);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stderr = stderr.trim();
        return Err(if stderr.is_empty() {
            anyhow::anyhow!("scp exited with code {code}")
        } else {
            anyhow::anyhow!("scp exited with code {code}: {stderr}")
        });
    }

    let status = command()
        .args(args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .await
        .context("failed to spawn scp process")?;

    if status.success() {
        info!("scp completed successfully");
        Ok(())
    } else {
        let code = status.code().unwrap_or(-1);
        Err(anyhow::anyhow!("scp exited with code {code}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn quiet_flag_inserted_once() {
        let mut argv = vec!["scp".to_string(), "-O".to_string()];
        quiet_scp_argv(&mut argv);
        quiet_scp_argv(&mut argv);
        assert_eq!(argv, ["scp", "-q", "-O"]);
    }

    fn conn(kerb: bool, bastion: Option<&str>) -> Connection {
        Connection {
            bastion: bastion.map(String::from),
            use_kerberos: kerb,
            ..Connection::new("x".into(), "target.example".into(), "alice".into(), 22)
        }
    }

    #[test]
    fn direct_upload_argv() {
        let (argv, _guard) = build_scp_argv(
            &conn(false, None),
            Path::new("/tmp/file.txt"),
            "/remote/file.txt",
            false,
            Direction::Upload,
        )
        .unwrap();

        assert_eq!(argv[0], "scp");
        // Direct SCP uses modern SFTP mode (no -O legacy shell path injection).
        assert!(!argv.contains(&"-O".to_string()));
        assert!(argv.contains(&"-P".to_string()));
        assert!(argv.contains(&"22".to_string()));
        assert!(
            argv.last()
                .unwrap()
                .contains("alice@target.example:/remote/file.txt")
        );
    }

    #[test]
    fn bastion_kerberos_upload_uses_wrapper() {
        let (argv, _guard) = build_scp_argv(
            &conn(true, Some("bastion.example")),
            Path::new("/tmp/file.txt"),
            "/remote/file.txt",
            false,
            Direction::Upload,
        )
        .unwrap();

        assert!(argv.contains(&"-S".to_string()));
        assert!(argv.contains(&"-O".to_string()));
    }

    #[test]
    fn wrapper_forwards_the_agent_only_when_opted_in() {
        let plain = render_bastion_wrapper(SCP_WRAPPER_TEMPLATE, &conn(true, Some("b.example")));
        assert!(
            plain.contains("exec ssh -T -K \"$username\"@b.example "),
            "{plain}"
        );
        assert!(!plain.contains("-A "), "{plain}");

        let mut forwarded = conn(true, Some("b.example"));
        forwarded.forward_agent = true;
        let script = render_bastion_wrapper(SCP_WRAPPER_TEMPLATE, &forwarded);
        assert!(
            script.contains("exec ssh -A -T -K \"$username\"@b.example "),
            "{script}"
        );
    }

    #[test]
    fn wrapper_uses_the_bastion_port_only_when_stored() {
        let mined =
            render_bastion_wrapper(SCP_WRAPPER_TEMPLATE, &conn(true, Some("b.example:2222")));
        assert!(
            mined.contains("-K -p 2222 \"$username\"@b.example "),
            "{mined}"
        );
        let plain = render_bastion_wrapper(SCP_WRAPPER_TEMPLATE, &conn(true, Some("b.example")));
        assert!(!plain.contains(" -p "), "{plain}");
    }

    #[test]
    fn jump_host_upload_uses_proxy_jump() {
        let (argv, _guard) = build_scp_argv(
            &conn(false, Some("jump.example")),
            Path::new("/tmp/file.txt"),
            "/remote/file.txt",
            false,
            Direction::Upload,
        )
        .unwrap();

        assert!(argv.iter().any(|a| a.contains("ProxyJump")));
        assert!(!argv.contains(&"-S".to_string()));
    }

    #[test]
    fn recursive_flag_added() {
        let (argv, _guard) = build_scp_argv(
            &conn(false, None),
            Path::new("/tmp/dir"),
            "/remote/dir",
            true,
            Direction::Upload,
        )
        .unwrap();

        assert!(argv.contains(&"-r".to_string()));
    }
}
