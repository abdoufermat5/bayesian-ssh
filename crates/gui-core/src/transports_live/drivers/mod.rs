//! Protocol-specific interactive stream drivers for [`super::ExternalTransportRegistry`].

mod consoles;
mod containers;

use anyhow::{Result, anyhow};
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::models::Connection;
use bayesian_ssh::services::transport::docker_exec::{self, DockerExecTarget};
use bayesian_ssh::services::transport::k8s_exec::{self, K8sExecTarget};
use bayesian_ssh::services::transport::proxmox_termproxy::{
    self, ProxmoxConsoleTarget, TermproxyCommand,
};
use bayesian_ssh::services::transport::ssm_ws;
use bayesian_ssh::services::transport::vmware_console::{
    self, VmwareConsoleMode, VmwareConsoleTarget,
};
use bayesian_ssh::services::transport::{
    PtyIo, RusshTransport, SshTransport, SubprocessTransport, TransportError,
};
use tokio::sync::mpsc;
use uuid::Uuid;

pub use self::consoles::{SsmTarget, parse_ssm_target};
use self::consoles::{drive_ssm_pty, resolve_proxmox_config, resolve_vmware_config};
use self::containers::drive_remote_docker_pty;
use super::{TransportControl, TransportProtocol};
use crate::terminal::SessionManager;

#[expect(
    clippy::too_many_arguments,
    reason = "internal stream dispatcher threads protocol session state"
)]
pub(super) async fn run_protocol_stream(
    protocol: TransportProtocol,
    host_uri: &str,
    conn: Option<&Connection>,
    workspace: Option<&str>,
    cols: u16,
    rows: u16,
    sessions: &SessionManager,
    session_id: Uuid,
    ctrl_rx: mpsc::Receiver<TransportControl>,
) -> Result<()> {
    match protocol {
        TransportProtocol::Kubernetes => {
            let target = K8sExecTarget::parse(host_uri)?;
            let (in_tx, resize_tx, out_rx) =
                k8s_exec::exec_pod_pty(&target, Vec::new(), cols, rows).await?;
            pump_channels(
                sessions,
                session_id,
                in_tx,
                Some(resize_tx),
                out_rx,
                ctrl_rx,
            )
            .await
        }
        TransportProtocol::Docker => {
            let target = DockerExecTarget::parse(host_uri)?;
            if target.ssh_host.is_some() {
                drive_remote_docker_pty(&target, cols, rows, sessions, session_id, ctrl_rx).await
            } else {
                let (in_tx, resize_tx, out_rx) =
                    docker_exec::exec_container_pty(&target, cols, rows).await?;
                pump_channels(
                    sessions,
                    session_id,
                    in_tx,
                    Some(resize_tx),
                    out_rx,
                    ctrl_rx,
                )
                .await
            }
        }
        TransportProtocol::Proxmox => {
            let target = ProxmoxConsoleTarget::parse(host_uri)?;
            let conn_owned = conn.cloned();
            let ws_owned = workspace.map(str::to_string);
            let cfg = tokio::task::spawn_blocking(move || {
                resolve_proxmox_config(conn_owned.as_ref(), ws_owned.as_deref())
            })
            .await
            .map_err(|e| anyhow!("Proxmox config worker panicked: {e}"))??;
            let (cmd_tx, mut out_rx) =
                proxmox_termproxy::connect_termproxy(&cfg, &target, cols, rows).await?;
            pump_proxmox(sessions, session_id, cmd_tx, &mut out_rx, ctrl_rx).await
        }
        TransportProtocol::Vmware => {
            let target = VmwareConsoleTarget::parse(host_uri)?;
            let conn_owned = conn.cloned();
            let ws_owned = workspace.map(str::to_string);
            let cfg = tokio::task::spawn_blocking(move || {
                resolve_vmware_config(conn_owned.as_ref(), ws_owned.as_deref())
            })
            .await
            .map_err(|e| anyhow!("VMware config worker panicked: {e}"))??;
            match target.mode {
                VmwareConsoleMode::Serial => {
                    let ports = vmware_console::discover_serial_ports(&cfg, &target.vm_id).await?;
                    let endpoint = ports.first().ok_or_else(|| {
                        anyhow!(
                            "no network serial port configured on VMware VM '{}'",
                            target.vm_id
                        )
                    })?;
                    let (in_tx, out_rx) = vmware_console::connect_serial_console(endpoint).await?;
                    pump_channels(sessions, session_id, in_tx, None, out_rx, ctrl_rx).await
                }
                VmwareConsoleMode::WebMks => {
                    let ticket = vmware_console::request_webmks_ticket(&cfg, &target.vm_id).await?;
                    let info = format!(
                        "[bssh] WebMKS ticket acquired for {}:{} (use ?mode=serial for VT console)\r\n",
                        ticket.host, ticket.port
                    );
                    sessions.feed_output(session_id, info.as_bytes());
                    Ok(())
                }
            }
        }
        TransportProtocol::Ssm => {
            let ssm = parse_ssm_target(host_uri, conn)?;
            let _ = ssm_ws::encode_terminal_size(cols, rows, 0)?;
            drive_ssm_pty(&ssm, cols, rows, sessions, session_id, ctrl_rx).await
        }
        TransportProtocol::Ssh => {
            let conn = conn.ok_or_else(|| {
                anyhow!("SSH protocol stream requires a Connection record for '{host_uri}'")
            })?;
            drive_ssh_stream(conn, cols, rows, sessions, session_id, ctrl_rx).await
        }
    }
}

async fn pump_channels(
    sessions: &SessionManager,
    session_id: Uuid,
    in_tx: mpsc::Sender<Vec<u8>>,
    resize_tx: Option<mpsc::Sender<(u16, u16)>>,
    mut out_rx: mpsc::Receiver<Vec<u8>>,
    mut ctrl_rx: mpsc::Receiver<TransportControl>,
) -> Result<()> {
    loop {
        tokio::select! {
            output = out_rx.recv() => match output {
                Some(bytes) => sessions.feed_output(session_id, &bytes),
                None => break,
            },
            ctrl = ctrl_rx.recv() => match ctrl {
                Some(TransportControl::Input(bytes)) => {
                    if in_tx.send(bytes).await.is_err() {
                        break;
                    }
                }
                Some(TransportControl::Resize { cols, rows }) => {
                    if let Some(ref tx) = resize_tx {
                        let _ = tx.send((cols, rows)).await;
                    }
                }
                Some(TransportControl::Close) | None => break,
            }
        }
    }
    Ok(())
}

async fn pump_proxmox(
    sessions: &SessionManager,
    session_id: Uuid,
    cmd_tx: mpsc::Sender<TermproxyCommand>,
    out_rx: &mut mpsc::Receiver<Vec<u8>>,
    mut ctrl_rx: mpsc::Receiver<TransportControl>,
) -> Result<()> {
    loop {
        tokio::select! {
            output = out_rx.recv() => match output {
                Some(bytes) => sessions.feed_output(session_id, &bytes),
                None => break,
            },
            ctrl = ctrl_rx.recv() => match ctrl {
                Some(TransportControl::Input(bytes)) => {
                    if cmd_tx.send(TermproxyCommand::Input(bytes)).await.is_err() {
                        break;
                    }
                }
                Some(TransportControl::Resize { cols, rows }) => {
                    let _ = cmd_tx.send(TermproxyCommand::Resize { cols, rows }).await;
                }
                Some(TransportControl::Close) | None => {
                    let _ = cmd_tx.send(TermproxyCommand::Close).await;
                    break;
                }
            }
        }
    }
    Ok(())
}

async fn drive_ssh_stream(
    conn: &Connection,
    cols: u16,
    rows: u16,
    sessions: &SessionManager,
    session_id: Uuid,
    ctrl_rx: mpsc::Receiver<TransportControl>,
) -> Result<()> {
    let cfg = tokio::task::spawn_blocking(|| AppConfig::load(None).unwrap_or_default())
        .await
        .unwrap_or_default();
    let (in_tx, in_rx) = mpsc::channel::<Vec<u8>>(128);
    let (out_tx, out_rx) = mpsc::channel::<Vec<u8>>(256);
    let (resize_tx, resize_rx) = mpsc::channel::<(u16, u16)>(32);

    let native = RusshTransport::new(cfg.clone());
    let io = PtyIo {
        rows,
        cols,
        stdin_rx: in_rx,
        output_tx: out_tx,
        resize_rx,
    };

    let (in_tx, resize_tx, out_rx, mut handle) = match native.open_shell(conn, io).await {
        Ok(handle) => (in_tx, resize_tx, out_rx, handle),
        Err(TransportError::Fallback(_)) => {
            let (s_in_tx, s_in_rx) = mpsc::channel::<Vec<u8>>(128);
            let (s_out_tx, s_out_rx) = mpsc::channel::<Vec<u8>>(256);
            let (s_res_tx, s_res_rx) = mpsc::channel::<(u16, u16)>(32);
            let sub = SubprocessTransport::new(cfg);
            let handle = sub
                .open_shell(
                    conn,
                    PtyIo {
                        rows,
                        cols,
                        stdin_rx: s_in_rx,
                        output_tx: s_out_tx,
                        resize_rx: s_res_rx,
                    },
                )
                .await
                .map_err(|e| anyhow!(e))?;
            (s_in_tx, s_res_tx, s_out_rx, handle)
        }
        Err(err) => return Err(anyhow!(err)),
    };

    let res = pump_channels(
        sessions,
        session_id,
        in_tx,
        Some(resize_tx),
        out_rx,
        ctrl_rx,
    )
    .await;
    handle.cancel();
    res
}
