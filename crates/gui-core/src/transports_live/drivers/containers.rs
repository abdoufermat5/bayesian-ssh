use std::io::{Read, Write};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, anyhow};
use bayesian_ssh::services::transport::docker_exec::DockerExecTarget;
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::terminal::SessionManager;
use crate::transports_live::TransportControl;

fn shell_single_quote(raw: &str) -> String {
    format!("'{}'", raw.replace('\'', "'\\''"))
}

pub(super) async fn drive_remote_docker_pty(
    target: &DockerExecTarget,
    cols: u16,
    rows: u16,
    sessions: &SessionManager,
    session_id: Uuid,
    mut ctrl_rx: mpsc::UnboundedReceiver<TransportControl>,
) -> Result<()> {
    let ssh_host = target
        .ssh_host
        .as_deref()
        .ok_or_else(|| anyhow!("remote Docker exec requires an SSH host"))?;

    let mut remote_cmd = String::from("docker exec -it");
    if let Some(ref user) = target.user
        && !user.trim().is_empty()
    {
        remote_cmd.push_str(" -u ");
        remote_cmd.push_str(&shell_single_quote(user.trim()));
    }
    remote_cmd.push(' ');
    remote_cmd.push_str(&shell_single_quote(&target.container));
    remote_cmd.push(' ');
    remote_cmd.push_str(&shell_single_quote(target.effective_shell()));

    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .context("failed to open PTY for remote Docker exec session")?;

    let mut cmd = CommandBuilder::new("ssh");
    cmd.args(["-tt", "--", ssh_host, &remote_cmd]);

    let mut child = pair
        .slave
        .spawn_command(cmd)
        .with_context(|| format!("failed to launch ssh docker exec on '{ssh_host}'"))?;
    drop(pair.slave);

    let mut reader = pair.master.try_clone_reader()?;
    let writer = Arc::new(Mutex::new(pair.master.take_writer()?));
    let master = Arc::new(Mutex::new(pair.master));
    let (out_tx, mut out_rx) = mpsc::channel::<Vec<u8>>(128);

    std::thread::Builder::new()
        .name(format!("bssh-docker-ssh-{session_id}"))
        .spawn(move || {
            let mut buf = [0u8; 4096];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if out_tx.blocking_send(buf[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                }
            }
        })
        .context("failed to spawn remote Docker PTY reader")?;

    loop {
        tokio::select! {
            chunk = out_rx.recv() => match chunk {
                Some(bytes) => sessions.feed_output(session_id, &bytes),
                None => break,
            },
            ctrl = ctrl_rx.recv() => match ctrl {
                Some(TransportControl::Input(bytes)) => {
                    let mut guard = writer.lock().unwrap_or_else(|p| p.into_inner());
                    if guard.write_all(&bytes).is_err() || guard.flush().is_err() {
                        break;
                    }
                }
                Some(TransportControl::Resize { cols, rows }) => {
                    let guard = master.lock().unwrap_or_else(|p| p.into_inner());
                    let _ = guard.resize(PtySize {
                        rows,
                        cols,
                        pixel_width: 0,
                        pixel_height: 0,
                    });
                }
                Some(TransportControl::Close) | None => break,
            }
        }
    }

    let _ = child.kill();
    Ok(())
}
