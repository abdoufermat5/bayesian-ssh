use super::tui::{FooterState, HeaderState, Out, Output, RawGuard, Term, Watcher};
use crate::cli::parser_ai::AiArgsWatch;
use crate::config::AppConfig;
use crate::services::ai::ai_dir;
use crate::services::ai::control_client::{ControlClient, RunHello, list_sockets};
use crate::services::ai::feed::{FeedContext, Folder, event_run_id};
use crate::services::ai::ipc::{ClientMsg, ServerMsg};
use crate::services::ai::types::{AiEvent, ApprovalRequest};
use crate::services::ai::ui::Style;
use anyhow::Result;
use chrono::Utc;
use crossterm::event::{self, Event, KeyEvent};
use std::collections::{HashMap, HashSet};
use std::io::IsTerminal;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// Whether a socket that was not joined is retried on the next tick.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Retry {
    /// Try again: the run may still be starting up.
    Again,
    /// The socket was stale and removed; do not look at it again.
    Never,
}

/// Everything the main loop reacts to.
pub(super) enum Msg {
    Joined {
        hello: RunHello,
        cmd: mpsc::UnboundedSender<ClientMsg>,
    },
    /// Connected but not wanted (`--run`), or not reachable.
    Skipped {
        socket: PathBuf,
        retry: Retry,
    },
    Server {
        run_id: String,
        msg: Box<ServerMsg>,
    },
    Gone {
        socket: PathBuf,
        run_id: String,
    },
    Key(KeyEvent),
}

pub(super) struct Pending {
    pub(super) run_id: String,
    pub(super) request: ApprovalRequest,
}

pub(super) struct Run {
    pub(super) hello: RunHello,
    pub(super) cmd: mpsc::UnboundedSender<ClientMsg>,
}

fn earlier_events(config: &AppConfig, run_id: &str) -> Vec<(chrono::DateTime<Utc>, AiEvent)> {
    let Ok(entries) = crate::services::ai::audit::read_entries(config) else {
        return Vec::new();
    };
    entries
        .into_iter()
        .filter(|e| event_run_id(&e.event) == run_id)
        .filter_map(|e| {
            let at = chrono::DateTime::parse_from_rfc3339(&e.ts).ok()?;
            Some((at.with_timezone(&Utc), e.event))
        })
        .collect()
}

/// One run: subscribe, replay what waits, then relay messages and send commands.
pub(super) async fn follow(
    mut c: ControlClient,
    mut cmd: mpsc::UnboundedReceiver<ClientMsg>,
    tx: mpsc::UnboundedSender<Msg>,
) {
    let run_id = c.hello.run_id.clone();
    let socket = c.socket.clone();
    let result: Result<()> = async {
        c.subscribe().await?;
        for request in c.pending().await? {
            let _ = tx.send(Msg::Server {
                run_id: run_id.clone(),
                msg: Box::new(ServerMsg::NewRequest { request }),
            });
        }
        loop {
            tokio::select! {
                m = c.recv() => {
                    let msg = m?;
                    if tx.send(Msg::Server { run_id: run_id.clone(), msg: Box::new(msg) }).is_err() {
                        return Ok(());
                    }
                }
                m = cmd.recv() => match m {
                    Some(m) => c.send(&m).await?,
                    None => return Ok(()),
                },
            }
        }
    }
    .await;
    if let Err(e) = result {
        tracing::debug!("watch: run {run_id}: {e}");
    }
    let _ = tx.send(Msg::Gone { socket, run_id });
}

async fn connect(socket: PathBuf, run: Option<String>, tx: mpsc::UnboundedSender<Msg>) {
    match ControlClient::connect(&socket, "bssh-cli").await {
        Ok(c) => {
            if run
                .as_deref()
                .is_some_and(|p| !c.hello.run_id.starts_with(p))
            {
                let _ = tx.send(Msg::Skipped {
                    socket,
                    retry: Retry::Never,
                });
                return;
            }
            let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
            let _ = tx.send(Msg::Joined {
                hello: c.hello.clone(),
                cmd: cmd_tx,
            });
            follow(c, cmd_rx, tx).await;
        }
        Err(e) => {
            let stale = e
                .chain()
                .filter_map(|c| c.downcast_ref::<std::io::Error>())
                .any(|io| {
                    matches!(
                        io.kind(),
                        std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound
                    )
                });
            if stale {
                let _ = std::fs::remove_file(&socket);
            }
            let _ = tx.send(Msg::Skipped {
                socket,
                retry: if stale { Retry::Never } else { Retry::Again },
            });
        }
    }
}

pub(super) async fn run(args: AiArgsWatch, config: AppConfig) -> Result<()> {
    let dir = ai_dir(&config);
    let output = if args.json {
        Output::Json
    } else {
        Output::Human
    };
    let term = if output.is_json()
        || !std::io::stdout().is_terminal()
        || !std::io::stdin().is_terminal()
    {
        Term::Piped
    } else {
        Term::Tty
    };
    let (tx, mut rx) = mpsc::unbounded_channel::<Msg>();

    let _raw = if term.is_tty() {
        Some(RawGuard::new()?)
    } else {
        None
    };
    let stop = Arc::new(AtomicBool::new(false));
    if term.is_tty() {
        let tx = tx.clone();
        let stop = stop.clone();
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                if event::poll(Duration::from_millis(100)).unwrap_or(false)
                    && let Ok(Event::Key(k)) = event::read()
                    && tx.send(Msg::Key(k)).is_err()
                {
                    break;
                }
            }
        });
    }

    let mut w = Watcher {
        style: Style::terminal(),
        ctx: FeedContext::default(),
        folder: Folder::default(),
        out: Out {
            term,
            footer: FooterState::Hidden,
        },
        output,
        term,
        host: args.host.clone(),
        runs: HashMap::new(),
        pending: Vec::new(),
        seen_requests: HashSet::new(),
        header: HeaderState::First,
        replayed: HashSet::new(),
        ended: HashSet::new(),
    };
    if !output.is_json() {
        w.print(&[
            format!("environment '{}'", config.environment),
            String::new(),
        ]);
        if list_sockets(&dir).is_empty() {
            w.print(&[
                "No agent is running yet. Start your agent (set up with `bssh ai install \
                 <client>`); it shows up here."
                    .into(),
                String::new(),
            ]);
        }
    }

    let mut known: HashSet<PathBuf> = HashSet::new();
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let mut last_event = Instant::now();

    loop {
        tokio::select! {
            _ = tick.tick() => {
                w.release_held(Utc::now());
                for sock in list_sockets(&dir) {
                    if known.insert(sock.clone()) {
                        tokio::spawn(connect(sock, args.run.clone(), tx.clone()));
                    }
                }
                if last_event.elapsed() > Duration::from_secs(2)
                    && let Some(l) = w.folder.flush(&w.style) {
                        w.print(&[l]);
                    }
            }
            _ = tokio::signal::ctrl_c(), if !term.is_tty() => break,
            msg = rx.recv() => {
                let Some(msg) = msg else { break };
                match msg {
                    Msg::Joined { hello, cmd } => {
                        let run_id = hello.run_id.clone();
                        w.joined(hello, cmd);
                        w.replay(earlier_events(&config, &run_id));
                    }
                    Msg::Skipped { socket, retry } => {
                        if retry == Retry::Again {
                            known.remove(&socket);
                        }
                    }
                    Msg::Server { run_id, msg } => {
                        last_event = Instant::now();
                        match *msg {
                            ServerMsg::Event { event } => w.event(event),
                            ServerMsg::NewRequest { request } => w.request(run_id, request),
                            ServerMsg::Error { message } if !w.output.is_json() => {
                                w.note(&format!("could not decide: {message}"));
                            }
                            _ => {}
                        }
                    }
                    Msg::Gone { socket, run_id } => {
                        known.remove(&socket);
                        w.gone(&run_id);
                    }
                    Msg::Key(k) => {
                        if w.key(k) {
                            break;
                        }
                    }
                }
            }
        }
    }
    stop.store(true, Ordering::Relaxed);
    w.out.finish();
    Ok(())
}
