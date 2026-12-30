use crate::cli::utils::{MAX_PARALLEL_HOSTS, resolve_connection};
use crate::config::AppConfig;
use crate::errors::SilentExit;
use crate::models::Connection;
use crate::services::SshService;
use crate::ui::{Glyph, Style, Table, Tone, heading};
use anyhow::{Result, bail};
use std::io::IsTerminal;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::process::Command;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

pub async fn execute(
    target: Option<String>,
    all: bool,
    tag: Option<String>,
    timeout: Option<u64>,
    config: AppConfig,
) -> Result<()> {
    let style = Style::terminal();
    let ssh_service = SshService::new(config.clone())?;
    let timeout_secs = timeout.unwrap_or(5);

    let targets: Vec<Connection> = if all {
        ssh_service.list_connections(None, false).await?
    } else if let Some(tag_name) = &tag {
        ssh_service.list_connections(Some(tag_name), false).await?
    } else if let Some(target_str) = &target {
        vec![resolve_connection(&ssh_service, target_str, "ping", true, &config).await?]
    } else {
        bail!("Specify a connection target, --all, or -g/--tag");
    };

    if targets.is_empty() {
        println!(
            "{} No connections matching criteria.",
            style.mark(Glyph::Dot)
        );
        return Ok(());
    }

    // A probe authenticates to the host, so a team-sync redirect needs the
    // same confirmation as a full session.
    for connection in &targets {
        ssh_service.confirm_pending_change(connection)?;
    }

    if targets.len() == 1 {
        let connection = &targets[0];
        println!(
            "{} Testing connectivity to {} ({})...",
            style.mark(Glyph::Running),
            style.paint(Tone::Strong, &connection.name),
            style.paint(Tone::Dim, &connection.host)
        );
        let extra_env = crate::services::credentials::askpass_env(
            &config,
            connection,
            std::io::stdin().is_terminal(),
        )?;
        let probe = ping_single_host(
            connection,
            timeout_secs,
            config.auth.agent_socket.as_deref(),
            &extra_env,
        )
        .await;
        let latency = format_latency(probe.elapsed);
        if probe.reachable {
            println!(
                "{} {} reachable {}",
                style.mark(Glyph::Ok),
                style.paint(Tone::Strong, &connection.name),
                style.paint(Tone::Dim, &format!("({latency})"))
            );
            return Ok(());
        }
        println!(
            "{} {} unreachable {}",
            style.mark(Glyph::Bad),
            style.paint(Tone::Strong, &connection.name),
            style.paint(Tone::Dim, &format!("({latency})"))
        );
        if !probe.stderr.is_empty() {
            println!("  {}", style.paint(Tone::Dim, probe.stderr.trim()));
        }
        return Err(anyhow::Error::new(SilentExit));
    }

    let total = targets.len();
    let dot = style.glyph(Glyph::Dot);
    let meta = format!("{total} host(s) {dot} timeout {timeout_secs}s");
    println!("{}", heading(&style, "SSH Ping", Some(&meta)));

    let semaphore = Arc::new(Semaphore::new(MAX_PARALLEL_HOSTS));
    let config = Arc::new(config);
    let cred_store = crate::services::credentials::CredentialStore::new(&config);
    if targets.iter().any(|c| cred_store.has_credential(c.id)) {
        let _ = crate::services::credentials::ensure_askpass_wrapper();
    }
    let mut set = JoinSet::new();

    for conn in targets {
        let semaphore = Arc::clone(&semaphore);
        let config = Arc::clone(&config);
        set.spawn(async move {
            // The semaphore is never closed, so acquire cannot fail.
            let _permit = semaphore.acquire_owned().await.ok();
            let extra_env = {
                let cfg = Arc::clone(&config);
                let c = conn.clone();
                tokio::task::spawn_blocking(move || {
                    crate::services::credentials::askpass_env(&cfg, &c, false)
                })
                .await
                .map_err(|e| anyhow::anyhow!("askpass task failed: {e}"))??
            };
            let probe = ping_single_host(
                &conn,
                timeout_secs,
                config.auth.agent_socket.as_deref(),
                &extra_env,
            )
            .await;
            Ok::<_, anyhow::Error>((conn, probe.reachable, probe.elapsed))
        });
    }

    let mut results = Vec::with_capacity(total);
    while let Some(res) = set.join_next().await {
        match res {
            Ok(Ok(entry)) => results.push(entry),
            Ok(Err(e)) => return Err(e),
            Err(e) => return Err(anyhow::anyhow!("ping task failed: {e}")),
        }
    }
    results.sort_by(|a, b| a.0.name.cmp(&b.0.name));

    let mut successful_count = 0;
    let mut table = Table::new(&["STATUS", "NAME", "ENDPOINT", "LATENCY"]).align_right(3);

    for (conn, success, duration) in &results {
        let latency = format_latency(*duration);
        let endpoint = style.paint(Tone::Dim, &format!("{}:{}", conn.host, conn.port));
        let (status, latency_cell) = if *success {
            successful_count += 1;
            (
                format!("{} {}", style.mark(Glyph::Ok), style.paint(Tone::Ok, "ok")),
                latency,
            )
        } else {
            (
                format!(
                    "{} {}",
                    style.mark(Glyph::Bad),
                    style.paint(Tone::Bad, "failed")
                ),
                style.paint(Tone::Dim, &latency),
            )
        };

        table.row(vec![
            status,
            style.paint(Tone::Strong, &conn.name),
            endpoint,
            latency_cell,
        ]);
    }

    println!("{}", table.render(&style));

    if successful_count == total {
        println!(
            "\n{} {successful_count}/{total} hosts reachable.",
            style.mark(Glyph::Ok)
        );
        Ok(())
    } else {
        println!(
            "\n{} {successful_count}/{total} hosts reachable ({} failed).",
            style.mark(Glyph::Bad),
            total - successful_count
        );
        Err(anyhow::Error::new(SilentExit))
    }
}

fn format_latency(duration: Duration) -> String {
    let ms = duration.as_secs_f64() * 1000.0;
    if ms >= 1000.0 {
        format!("{:.2} s", duration.as_secs_f64())
    } else {
        format!("{ms:.1} ms")
    }
}

/// Build the `ssh` argv for a non-interactive reachability probe.
///
/// All options precede the destination and `--` ends option parsing, so a
/// host/user value starting with `-` can never be read as an ssh option.
/// Bastion handling mirrors the subprocess transport: Kerberos + bastion is
/// an *interactive* bastion (ssh to the bastion, whose port comes from the
/// stored value when there is one and from ~/.ssh/config otherwise, and pass
/// `user@target` as its sole argument); otherwise the bastion is a classic
/// jump host reached via `-J`, so `ConnectTimeout`/`BatchMode` cover both hops.
#[cfg(test)]
fn ping_args(connection: &Connection, timeout_secs: u64) -> Vec<String> {
    ping_args_with_password(connection, timeout_secs, false)
}

fn ping_args_with_password(
    connection: &Connection,
    timeout_secs: u64,
    allow_password: bool,
) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "-o".into(),
        format!("ConnectTimeout={}", timeout_secs),
        "-o".into(),
        if allow_password {
            "NumberOfPasswordPrompts=1".into()
        } else {
            "BatchMode=yes".into()
        },
    ];
    if connection.use_kerberos {
        args.extend(["-o".into(), "GSSAPIAuthentication=yes".into()]);
    }
    if let Some(key_path) = &connection.key_path {
        args.extend(["-i".into(), key_path.clone()]);
    }
    let target = format!("{}@{}", connection.user, connection.host);
    if let Some(bastion) = &connection.bastion {
        let bastion_user = connection
            .bastion_user
            .as_deref()
            .unwrap_or(&connection.user);
        let (bastion_host, bastion_port) = crate::models::split_bastion(bastion);
        if connection.use_kerberos {
            args.extend(["-o".into(), "GSSAPIDelegateCredentials=yes".into()]);
            if let Some(port) = bastion_port {
                args.extend(["-p".into(), port.to_string()]);
            }
            args.extend([
                "--".into(),
                format!("{bastion_user}@{bastion_host}"),
                target,
            ]);
            return args;
        }
        args.extend(["-J".into(), format!("{bastion_user}@{bastion}")]);
    }
    args.extend([
        "-p".into(),
        connection.port.to_string(),
        "--".into(),
        target,
        "exit 0".into(),
    ]);
    args
}

/// Outcome of one reachability probe.
struct PingProbe {
    reachable: bool,
    elapsed: Duration,
    stderr: String,
}

/// `agent` is the configured ssh-agent socket (`auth.agent_socket`), if any.
async fn ping_single_host(
    connection: &Connection,
    timeout_secs: u64,
    agent: Option<&std::path::Path>,
    extra_env: &[(String, String)],
) -> PingProbe {
    let start_time = Instant::now();
    let mut cmd = Command::new("ssh");
    if let Some(sock) = agent {
        cmd.env(crate::services::auth::SSH_AUTH_SOCK, sock);
    }
    cmd.envs(extra_env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    cmd.args(ping_args_with_password(
        connection,
        timeout_secs,
        !extra_env.is_empty(),
    ))
    .stdin(std::process::Stdio::null())
    .kill_on_drop(true);

    // ConnectTimeout only bounds the TCP connect; also cap the whole probe so
    // a stalled handshake or auth exchange cannot hang the command.
    let overall = Duration::from_secs(timeout_secs.saturating_mul(2).saturating_add(5));
    match tokio::time::timeout(overall, cmd.output()).await {
        Ok(Ok(output)) => {
            let stderr = String::from_utf8_lossy(&output.stderr).to_string();
            PingProbe {
                reachable: output.status.success(),
                elapsed: start_time.elapsed(),
                stderr,
            }
        }
        Ok(Err(e)) => PingProbe {
            reachable: false,
            elapsed: start_time.elapsed(),
            stderr: e.to_string(),
        },
        Err(_) => PingProbe {
            reachable: false,
            elapsed: start_time.elapsed(),
            stderr: format!("timed out after {}s", overall.as_secs()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn(bastion: Option<&str>) -> Connection {
        make_conn(bastion, false)
    }

    fn kerberos_conn(bastion: Option<&str>) -> Connection {
        make_conn(bastion, true)
    }

    fn make_conn(bastion: Option<&str>, kerberos: bool) -> Connection {
        Connection {
            bastion: bastion.map(String::from),
            bastion_user: Some("jump".into()),
            use_kerberos: kerberos,
            ..Connection::new(
                "web".into(),
                "web.example.com".into(),
                "deploy".into(),
                2222,
            )
        }
    }

    #[test]
    fn direct_probe_targets_host_after_option_terminator() {
        let args = ping_args(&conn(None), 5);
        let n = args.len();
        assert_eq!(&args[n - 3..], ["--", "deploy@web.example.com", "exit 0"]);
        assert!(args.contains(&"ConnectTimeout=5".to_string()));
        assert!(!args.contains(&"-J".to_string()));
    }

    #[test]
    fn jump_host_probe_uses_proxyjump() {
        let args = ping_args(&conn(Some("bastion.corp")), 5);
        let j = args.iter().position(|a| a == "-J").expect("-J present");
        assert_eq!(args[j + 1], "jump@bastion.corp");
        let n = args.len();
        assert_eq!(&args[n - 3..], ["--", "deploy@web.example.com", "exit 0"]);
        let p = args.iter().position(|a| a == "-p").unwrap();
        assert_eq!(args[p + 1], "2222");
    }

    #[test]
    fn interactive_bastion_probe_passes_target_as_sole_argument() {
        let args = ping_args(&kerberos_conn(Some("bastion.corp")), 5);
        let n = args.len();
        assert_eq!(
            &args[n - 3..],
            ["--", "jump@bastion.corp", "deploy@web.example.com"]
        );
        // No stored port: ~/.ssh/config decides, not a hard-coded 22.
        assert!(!args.contains(&"-p".to_string()));
        assert!(args.contains(&"BatchMode=yes".to_string()));
        assert!(!args.contains(&"-J".to_string()));

        let password_args = ping_args_with_password(&conn(None), 5, true);
        assert!(password_args.contains(&"NumberOfPasswordPrompts=1".to_string()));
        assert!(!password_args.contains(&"BatchMode=yes".to_string()));

        let args = ping_args(&kerberos_conn(Some("bastion.corp:2200")), 5);
        let p = args.iter().position(|a| a == "-p").expect("-p present");
        assert_eq!(args[p + 1], "2200");
        assert!(args.contains(&"jump@bastion.corp".to_string()));
    }
}
