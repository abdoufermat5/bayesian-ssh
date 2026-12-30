//! CLI entry point for the `bssh-mux` resilient session multiplexer.

use anyhow::{Context, Result, bail};
use bssh_mux::client::{MuxClient, MuxEvent};
use bssh_mux::protocol::MuxSessionInfo;
use bssh_mux::server::{MuxServer, default_socket_path};
use clap::{Parser, Subcommand};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use uuid::Uuid;

const DEFAULT_COLS: u16 = 120;
const DEFAULT_ROWS: u16 = 34;
const DAEMON_START_ATTEMPTS: usize = 60;

fn daemon_start_poll_delay(attempt: usize) -> Duration {
    match attempt {
        0 => Duration::from_millis(10),
        1 => Duration::from_millis(20),
        _ => Duration::from_millis(50),
    }
}

#[derive(Debug, Parser)]
#[command(
    name = "bssh-mux",
    about = "Bayesian SSH resilient session multiplexer"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run the persistent PTY session daemon on a Unix domain socket.
    Daemon {
        /// Override the Unix domain socket path.
        #[arg(long)]
        socket: Option<PathBuf>,
    },
    /// List sessions managed by a running daemon.
    List {
        /// Override the Unix domain socket path.
        #[arg(long)]
        socket: Option<PathBuf>,
    },
    /// Attach to an existing session by UUID or name.
    Attach {
        /// Session UUID or name to attach to.
        id: String,
        /// Override the Unix domain socket path.
        #[arg(long)]
        socket: Option<PathBuf>,
    },
    /// Attach to an existing alive session by name/UUID, or create a new one
    /// (auto-starting the background daemon if needed).
    AttachOrNew {
        /// Session name or UUID.
        name: String,
        /// Override the Unix domain socket path.
        #[arg(long)]
        socket: Option<PathBuf>,
        /// Optional shell executable for newly created sessions.
        #[arg(long)]
        shell: Option<String>,
    },
    /// Print the `bssh-mux` version.
    Version,
}

struct RawModeGuard(bool);

impl RawModeGuard {
    fn enter_if_tty() -> Self {
        if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
            Self(crossterm::terminal::enable_raw_mode().is_ok())
        } else {
            Self(false)
        }
    }
}

impl Drop for RawModeGuard {
    fn drop(&mut self) {
        if self.0 {
            let _ = crossterm::terminal::disable_raw_mode();
        }
    }
}

fn current_terminal_size() -> (u16, u16) {
    if std::io::stdout().is_terminal()
        && let Ok((cols, rows)) = crossterm::terminal::size()
        && cols > 0
        && rows > 0
    {
        return (cols.max(20), rows.max(5));
    }
    (DEFAULT_COLS, DEFAULT_ROWS)
}

fn resolve_existing_session(sessions: &[MuxSessionInfo], target: &str) -> Option<Uuid> {
    let trimmed = target.trim();
    if let Ok(uuid) = Uuid::parse_str(trimmed) {
        return sessions.iter().find(|s| s.id == uuid).map(|s| s.id);
    }
    sessions
        .iter()
        .rev()
        .find(|s| s.alive && s.name == trimmed)
        .map(|s| s.id)
}

async fn connect_or_start_daemon(socket_path: &Path) -> Result<MuxClient> {
    if let Ok(client) = MuxClient::connect(socket_path).await {
        return Ok(client);
    }

    let exe = std::env::current_exe().context("locating current bssh-mux binary")?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("daemon")
        .arg("--socket")
        .arg(socket_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd.spawn()
        .with_context(|| format!("spawning bssh-mux daemon for {}", socket_path.display()))?;

    let mut last_err = None;
    for attempt in 0..DAEMON_START_ATTEMPTS {
        tokio::time::sleep(daemon_start_poll_delay(attempt)).await;
        match MuxClient::connect(socket_path).await {
            Ok(client) => return Ok(client),
            Err(err) => last_err = Some(err),
        }
    }

    Err(last_err.unwrap_or_else(|| {
        anyhow::anyhow!(
            "timed out waiting for bssh-mux daemon at {}",
            socket_path.display()
        )
    }))
}

async fn attach_interactive(client: &MuxClient, session_id: Uuid) -> Result<()> {
    let (cols, rows) = current_terminal_size();
    let _ = client.resize(session_id, cols, rows).await;

    let attached = client.attach(session_id, 0).await?;
    let mut event_rx = client
        .take_event_rx()
        .await
        .context("missing mux event stream receiver")?;

    let _raw_guard = RawModeGuard::enter_if_tty();

    let mut stdout = tokio::io::stdout();
    for chunk in attached.replay_chunks {
        stdout.write_all(&chunk.data).await?;
    }
    stdout.flush().await?;

    let mut stdin = tokio::io::stdin();
    let mut stdin_buf = [0u8; 4096];

    #[cfg(unix)]
    let mut sigwinch =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::window_change()).ok();

    loop {
        #[cfg(unix)]
        let winch_fut = async {
            if let Some(sig) = sigwinch.as_mut() {
                sig.recv().await.is_some()
            } else {
                std::future::pending::<bool>().await
            }
        };
        #[cfg(not(unix))]
        let winch_fut = std::future::pending::<bool>();

        tokio::select! {
            read = stdin.read(&mut stdin_buf) => {
                match read {
                    Ok(0) => {
                        let _ = client.detach(session_id).await;
                        break;
                    }
                    Ok(n) => {
                        client.send_input(session_id, &stdin_buf[..n]).await?;
                    }
                    Err(err) => return Err(err.into()),
                }
            }
            event = event_rx.recv() => {
                match event {
                    Some(MuxEvent::Output { session_id: ev_id, data, .. }) if ev_id == session_id => {
                        stdout.write_all(&data).await?;
                        let mut exited = false;
                        while let Ok(queued) = event_rx.try_recv() {
                            match queued {
                                MuxEvent::Output { session_id: next_id, data, .. } if next_id == session_id => {
                                    stdout.write_all(&data).await?;
                                }
                                MuxEvent::Exited { session_id: next_id, .. } if next_id == session_id => {
                                    exited = true;
                                    break;
                                }
                                _ => {}
                            }
                        }
                        stdout.flush().await?;
                        if exited {
                            break;
                        }
                    }
                    Some(MuxEvent::Exited { session_id: ev_id, .. }) if ev_id == session_id => {
                        break;
                    }
                    Some(_) => {}
                    None => break,
                }
            }
            resized = winch_fut => {
                if resized {
                    let (new_cols, new_rows) = current_terminal_size();
                    let _ = client.resize(session_id, new_cols, new_rows).await;
                }
            }
        }
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();
    match cli.command {
        Command::Daemon { socket } => {
            let socket_path = socket.unwrap_or_else(default_socket_path);
            let server = MuxServer::new(socket_path);
            server.run().await
        }
        Command::List { socket } => {
            let socket_path = socket.unwrap_or_else(default_socket_path);
            let client = MuxClient::connect(&socket_path).await?;
            let sessions = client.list_sessions().await?;
            if sessions.is_empty() {
                println!("no sessions");
                return Ok(());
            }
            for s in sessions {
                let status = if s.alive {
                    "alive".to_string()
                } else {
                    format!(
                        "exited({})",
                        s.exit_code
                            .map(|c| c.to_string())
                            .unwrap_or_else(|| "?".into())
                    )
                };
                println!(
                    "{}\t{}\t{}x{}\t{}\tseq={}\tclients={}\tcwd={}",
                    s.id,
                    s.name,
                    s.cols,
                    s.rows,
                    status,
                    s.latest_seq,
                    s.attached_clients,
                    s.last_cwd.as_deref().unwrap_or("-"),
                );
            }
            Ok(())
        }
        Command::Attach { id, socket } => {
            let socket_path = socket.unwrap_or_else(default_socket_path);
            let client = MuxClient::connect(&socket_path).await?;
            let target = id.trim();
            let session_id = if let Ok(uuid) = Uuid::parse_str(target) {
                uuid
            } else {
                let sessions = client.list_sessions().await?;
                match resolve_existing_session(&sessions, target) {
                    Some(uuid) => uuid,
                    None => bail!("no active session found matching '{target}'"),
                }
            };
            attach_interactive(&client, session_id).await
        }
        Command::AttachOrNew {
            name,
            socket,
            shell,
        } => {
            let socket_path = socket.unwrap_or_else(default_socket_path);
            let client = connect_or_start_daemon(&socket_path).await?;
            let trimmed = name.trim();
            let session_name = if trimmed.is_empty() { "bssh" } else { trimmed };
            let sessions = client.list_sessions().await?;
            let session_id = match resolve_existing_session(&sessions, session_name) {
                Some(existing) => existing,
                None => {
                    let (cols, rows) = current_terminal_size();
                    client
                        .create_session(session_name, cols, rows, shell)
                        .await?
                }
            };
            attach_interactive(&client, session_id).await
        }
        Command::Version => {
            println!("bssh-mux {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_session(id: Uuid, name: &str, alive: bool) -> MuxSessionInfo {
        MuxSessionInfo {
            id,
            name: name.to_string(),
            cols: 120,
            rows: 34,
            created_at_ms: 0,
            alive,
            exit_code: (!alive).then_some(0),
            latest_seq: 0,
            last_cwd: None,
            last_command_marker: None,
            attached_clients: 0,
        }
    }

    #[test]
    fn cli_parses_attach_or_new_subcommand() {
        let cli = Cli::try_parse_from(["bssh-mux", "attach-or-new", "ipa01"]).unwrap();
        match cli.command {
            Command::AttachOrNew {
                name,
                socket,
                shell,
            } => {
                assert_eq!(name, "ipa01");
                assert!(socket.is_none());
                assert!(shell.is_none());
            }
            other => panic!("expected AttachOrNew, got {other:?}"),
        }
    }

    #[test]
    fn resolve_existing_session_prefers_latest_alive_by_name_or_uuid() {
        let dead_id = Uuid::new_v4();
        let alive_old = Uuid::new_v4();
        let alive_new = Uuid::new_v4();
        let sessions = vec![
            sample_session(alive_old, "ipa01", true),
            sample_session(alive_new, "ipa01", true),
            sample_session(dead_id, "ipa01", false),
        ];

        assert_eq!(
            resolve_existing_session(&sessions, "ipa01"),
            Some(alive_new)
        );
        assert_eq!(
            resolve_existing_session(&sessions, &dead_id.to_string()),
            Some(dead_id)
        );
        assert_eq!(resolve_existing_session(&sessions, "missing"), None);
    }
}
