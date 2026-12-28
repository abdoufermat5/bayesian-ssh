//! Raw-mode PTY bridging and provider-specific interactive console runners.

use super::providers::{resolve_proxmox_config, resolve_vmware_config};
use super::{ConsoleRoute, parse_console_route};
use crate::database::Database;
use crate::models::Connection;
use crate::services::inventory::proxmox::ProxmoxConfig;
use crate::services::inventory::vmware::VmwareConfig;
use crate::services::transport::docker_exec::{self, DockerExecTarget};
use crate::services::transport::k8s_exec::{self, K8sExecTarget};
use crate::services::transport::proxmox_termproxy::{self, ProxmoxConsoleTarget, TermproxyCommand};
use crate::services::transport::types::PtyIo;
use crate::services::transport::vmware_console::{self, VmwareConsoleMode, VmwareConsoleTarget};
use anyhow::{Context, Result, anyhow, bail};
use crossterm::terminal::{disable_raw_mode, enable_raw_mode, size};
use std::io::Read;
use std::process::{Command, Stdio};
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;

/// RAII guard that ensures terminal raw mode is restored on normal return, error, or panic.
struct RawModeGuard {
    active: bool,
}

impl RawModeGuard {
    fn enter() -> Result<Self> {
        enable_raw_mode().context("failed to enable terminal raw mode for console session")?;
        Ok(Self { active: true })
    }
}

impl Drop for RawModeGuard {
    fn drop(&mut self) {
        if self.active {
            let _ = disable_raw_mode();
        }
    }
}

/// Run an interactive CLI console session for `uri`, returning the exit status code.
///
/// For direct terminal transports (`pve://`, `vsphere://`, local `docker://`,
/// `k8s://`), enters raw mode with an RAII restore guard, spawns a stdin reader
/// thread and `SIGWINCH` watcher, and bridges I/O through a [`PtyIo`] channel pair
/// on a dedicated Tokio runtime thread so this function is safe to call from both
/// synchronous and async callers.
pub fn run_console_session(db: &Database, conn: &Connection, uri: &str) -> Result<i32> {
    let route = parse_console_route(uri)?;

    match route {
        ConsoleRoute::DockerRemote {
            ssh_host,
            container,
            shell,
            user,
        } => run_docker_remote(&ssh_host, &container, shell.as_deref(), user.as_deref()),
        ConsoleRoute::AwsSsm {
            region,
            instance_id,
        } => run_aws_ssm(region.as_deref(), &instance_id),
        ConsoleRoute::Proxmox(target) => {
            let cfg = resolve_proxmox_config(db, conn)?;
            run_with_pty_bridge(move |io| async move { bridge_proxmox(cfg, target, io).await })
        }
        ConsoleRoute::Vmware(target) => {
            if target.mode == VmwareConsoleMode::WebMks {
                bail!(
                    "VMware WebMKS is a graphical console and cannot run in a terminal. \
                     Open this host in the bssh desktop app, or configure a network serial port \
                     and connect with `?mode=serial`."
                );
            }
            let cfg = resolve_vmware_config(db, conn)?;
            run_with_pty_bridge(move |io| async move { bridge_vmware(cfg, target, io).await })
        }
        ConsoleRoute::DockerLocal(target) => {
            run_with_pty_bridge(move |io| async move { bridge_docker_local(target, io).await })
        }
        ConsoleRoute::Kubernetes(target) => {
            run_with_pty_bridge(move |io| async move { bridge_k8s(target, io).await })
        }
    }
}

fn run_docker_remote(
    ssh_host: &str,
    container: &str,
    shell: Option<&str>,
    user: Option<&str>,
) -> Result<i32> {
    if ssh_host.starts_with('-') {
        bail!("invalid SSH host '{ssh_host}': cannot start with '-'");
    }
    if container.starts_with('-') {
        bail!("invalid container name '{container}': cannot start with '-'");
    }

    let mut args = vec![
        "-tt".to_string(),
        "--".to_string(),
        ssh_host.to_string(),
        "docker".to_string(),
        "exec".to_string(),
        "-it".to_string(),
    ];
    if let Some(u) = user {
        args.push("-u".to_string());
        args.push(u.to_string());
    }
    args.push(container.to_string());
    args.push(shell.unwrap_or("sh").to_string());

    spawn_interactive_command(
        "ssh",
        &args,
        "ensure the OpenSSH client (`ssh`) is installed and on PATH",
    )
}

fn run_aws_ssm(region: Option<&str>, instance_id: &str) -> Result<i32> {
    if instance_id.starts_with('-') {
        bail!("invalid SSM instance id '{instance_id}': cannot start with '-'");
    }
    let mut args = vec![
        "ssm".to_string(),
        "start-session".to_string(),
        "--target".to_string(),
        instance_id.to_string(),
    ];
    if let Some(reg) = region {
        if reg.starts_with('-') {
            bail!("invalid AWS region '{reg}': cannot start with '-'");
        }
        args.push("--region".to_string());
        args.push(reg.to_string());
    }

    spawn_interactive_command(
        "aws",
        &args,
        "install the AWS CLI and Session Manager plugin",
    )
}

fn spawn_interactive_command(bin: &str, args: &[String], hint: &str) -> Result<i32> {
    let status = Command::new(bin)
        .args(args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                anyhow!("`{bin}` not found in PATH — {hint}")
            } else {
                anyhow!("failed to run `{bin}`: {err}")
            }
        })?;
    Ok(status.code().unwrap_or(1))
}

/// Set up raw mode, stdin reader thread, `SIGWINCH` watcher, and [`PtyIo`] channels,
/// then execute `runner` on a dedicated single-thread Tokio runtime so calling from
/// inside an existing Tokio runtime never panics.
fn run_with_pty_bridge<F, Fut>(runner: F) -> Result<i32>
where
    F: FnOnce(PtyIo) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = Result<i32>>,
{
    let (cols, rows) = size().unwrap_or((80, 24));
    let _raw_guard = RawModeGuard::enter()?;

    let (stdin_tx, stdin_rx) = mpsc::channel::<Vec<u8>>(64);
    let (output_tx, mut output_rx) = mpsc::channel::<Vec<u8>>(256);
    let (resize_tx, resize_rx) = mpsc::channel::<(u16, u16)>(32);

    // Keystrokes come from a plain thread so a pending stdin read never keeps
    // the Tokio runtime alive after the remote console exits.
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin();
        let mut buf = [0u8; 4096];
        loop {
            match stdin.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if stdin_tx.blocking_send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
            }
        }
    });

    let io = PtyIo {
        rows,
        cols,
        stdin_rx,
        output_tx,
        resize_rx,
    };

    let handle = std::thread::spawn(move || -> Result<i32> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .context("failed to start console Tokio runtime")?;

        runtime.block_on(async move {
            let stdout_task = tokio::spawn(async move {
                let mut stdout = tokio::io::stdout();
                while let Some(chunk) = output_rx.recv().await {
                    if stdout.write_all(&chunk).await.is_err() {
                        break;
                    }
                    let _ = stdout.flush().await;
                }
            });

            #[cfg(unix)]
            let resize_task = tokio::spawn(async move {
                let Ok(mut sigwinch) =
                    tokio::signal::unix::signal(tokio::signal::unix::SignalKind::window_change())
                else {
                    return;
                };
                while sigwinch.recv().await.is_some() {
                    if let Ok((c, r)) = size()
                        && resize_tx.send((c, r)).await.is_err()
                    {
                        break;
                    }
                }
            });

            #[cfg(not(unix))]
            let resize_task = tokio::spawn(async move {
                let _ = resize_tx;
            });

            let result = runner(io).await;
            resize_task.abort();
            let _ = stdout_task.await;
            result
        })
    });

    match handle.join() {
        Ok(res) => res,
        Err(_) => bail!("console session thread panicked"),
    }
}

async fn bridge_proxmox(
    cfg: ProxmoxConfig,
    target: ProxmoxConsoleTarget,
    io: PtyIo,
) -> Result<i32> {
    let (cmd_tx, mut out_rx) =
        proxmox_termproxy::connect_termproxy(&cfg, &target, io.cols, io.rows).await?;
    let PtyIo {
        mut stdin_rx,
        output_tx,
        mut resize_rx,
        ..
    } = io;

    let mut stdin_closed = false;
    let mut resize_closed = false;

    loop {
        tokio::select! {
            data = stdin_rx.recv(), if !stdin_closed => {
                match data {
                    Some(bytes) => {
                        if cmd_tx.send(TermproxyCommand::Input(bytes)).await.is_err() {
                            break;
                        }
                    }
                    None => {
                        stdin_closed = true;
                        let _ = cmd_tx.send(TermproxyCommand::Close).await;
                    }
                }
            }
            dims = resize_rx.recv(), if !resize_closed => {
                match dims {
                    Some((cols, rows)) => {
                        if cmd_tx.send(TermproxyCommand::Resize { cols, rows }).await.is_err() {
                            break;
                        }
                    }
                    None => resize_closed = true,
                }
            }
            chunk = out_rx.recv() => {
                match chunk {
                    Some(bytes) => {
                        if output_tx.send(bytes).await.is_err() {
                            break;
                        }
                    }
                    None => break,
                }
            }
        }
    }

    let _ = cmd_tx.send(TermproxyCommand::Close).await;
    Ok(0)
}

async fn bridge_vmware(cfg: VmwareConfig, target: VmwareConsoleTarget, io: PtyIo) -> Result<i32> {
    let ports = vmware_console::discover_serial_ports(&cfg, &target.vm_id).await?;
    let Some(endpoint) = ports.first() else {
        bail!(
            "VM '{}' on '{}' has no network-backed serial port configured. \
             Add a network serial port in vSphere or open the VM in the bssh desktop app for WebMKS.",
            target.vm_id,
            target.host
        );
    };
    let (input_tx, mut out_rx) = vmware_console::connect_serial_console(endpoint).await?;
    bridge_raw_channels(io, input_tx, None, &mut out_rx).await
}

async fn bridge_docker_local(target: DockerExecTarget, io: PtyIo) -> Result<i32> {
    let (input_tx, resize_tx, mut out_rx) =
        docker_exec::exec_container_pty(&target, io.cols, io.rows).await?;
    bridge_raw_channels(io, input_tx, Some(resize_tx), &mut out_rx).await
}

async fn bridge_k8s(target: K8sExecTarget, io: PtyIo) -> Result<i32> {
    let (input_tx, resize_tx, mut out_rx) =
        k8s_exec::exec_pod_pty(&target, Vec::new(), io.cols, io.rows).await?;
    bridge_raw_channels(io, input_tx, Some(resize_tx), &mut out_rx).await
}

async fn bridge_raw_channels(
    io: PtyIo,
    input_tx: mpsc::Sender<Vec<u8>>,
    resize_tx: Option<mpsc::Sender<(u16, u16)>>,
    out_rx: &mut mpsc::Receiver<Vec<u8>>,
) -> Result<i32> {
    let PtyIo {
        mut stdin_rx,
        output_tx,
        mut resize_rx,
        ..
    } = io;

    let mut stdin_closed = false;
    let mut resize_closed = resize_tx.is_none();

    loop {
        tokio::select! {
            data = stdin_rx.recv(), if !stdin_closed => {
                match data {
                    Some(bytes) => {
                        if input_tx.send(bytes).await.is_err() {
                            break;
                        }
                    }
                    None => stdin_closed = true,
                }
            }
            dims = resize_rx.recv(), if !resize_closed => {
                match dims {
                    Some((cols, rows)) => {
                        if let Some(ref tx) = resize_tx
                            && tx.send((cols, rows)).await.is_err()
                        {
                            resize_closed = true;
                        }
                    }
                    None => resize_closed = true,
                }
            }
            chunk = out_rx.recv() => {
                match chunk {
                    Some(bytes) => {
                        if output_tx.send(bytes).await.is_err() {
                            break;
                        }
                    }
                    None => break,
                }
            }
        }
    }

    Ok(0)
}
