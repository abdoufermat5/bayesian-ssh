//! CLI entry point for the `bssh-mux` resilient session multiplexer.

use anyhow::{Context, Result};
use bssh_mux::client::{MuxClient, MuxEvent};
use bssh_mux::server::{MuxServer, default_socket_path};
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use uuid::Uuid;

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
    /// Attach to an existing session by UUID.
    Attach {
        /// Session UUID to attach to.
        id: String,
        /// Override the Unix domain socket path.
        #[arg(long)]
        socket: Option<PathBuf>,
    },
    /// Print the `bssh-mux` version.
    Version,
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
            let session_id = Uuid::parse_str(id.trim())
                .with_context(|| format!("invalid session UUID: {id}"))?;
            let socket_path = socket.unwrap_or_else(default_socket_path);
            let client = MuxClient::connect(&socket_path).await?;
            let attached = client.attach(session_id, 0).await?;
            let mut event_rx = client
                .take_event_rx()
                .await
                .context("missing mux event stream receiver")?;

            let mut stdout = tokio::io::stdout();
            for chunk in attached.replay_chunks {
                stdout.write_all(&chunk.data).await?;
            }
            stdout.flush().await?;

            let mut stdin = tokio::io::stdin();
            let mut stdin_buf = [0u8; 4096];

            loop {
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
                                stdout.flush().await?;
                            }
                            Some(MuxEvent::Exited { session_id: ev_id, .. }) if ev_id == session_id => {
                                break;
                            }
                            Some(_) => {}
                            None => break,
                        }
                    }
                }
            }
            Ok(())
        }
        Command::Version => {
            println!("bssh-mux {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
    }
}
