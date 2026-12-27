//! Protocol-specific interactive stream drivers for [`super::ExternalTransportRegistry`].

use std::io::{Read, Write};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, anyhow, bail};
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::database::Database;
use bayesian_ssh::models::{Connection, Source, SourceKind};
use bayesian_ssh::services::inventory::proxmox::ProxmoxConfig;
use bayesian_ssh::services::inventory::vmware::VmwareConfig;
use bayesian_ssh::services::transport::cloud::CloudTransport;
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
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use tokio::sync::mpsc;
use uuid::Uuid;

use super::{TransportControl, TransportProtocol};
use crate::terminal::SessionManager;

/// Parsed `ssm://` target supporting both `ssm://<instance>[?region=&profile=]`
/// and `ssm://<region>/<instance>[?profile=]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SsmTarget {
    pub instance_id: String,
    pub region: Option<String>,
    pub profile: Option<String>,
}

pub fn parse_ssm_target(host_uri: &str, conn: Option<&Connection>) -> Result<SsmTarget> {
    let trimmed = host_uri.trim();
    let parsed_cloud = CloudTransport::parse(trimmed)
        .ok_or_else(|| anyhow!("invalid AWS SSM URI '{trimmed}': expected 'ssm://' scheme"))?;
    let CloudTransport::AwsSsm {
        region: cloud_region,
        profile,
    } = parsed_cloud
    else {
        bail!("URI '{trimmed}' is not an AWS SSM target");
    };

    let rest = trimmed.strip_prefix("ssm://").unwrap_or_default();
    let (path_part, query_part) = rest.split_once('?').unwrap_or((rest, ""));
    let segments: Vec<&str> = path_part
        .trim_matches('/')
        .split('/')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();

    let mut query_region = None;
    for pair in query_part.split('&') {
        if let Some((k, v)) = pair.split_once('=')
            && k == "region"
            && !v.trim().is_empty()
        {
            query_region = Some(v.trim().to_string());
        }
    }

    let (instance_id, region) = match segments.as_slice() {
        [region_seg, inst] => ((*inst).to_string(), Some((*region_seg).to_string())),
        [single] if single.starts_with("i-") || single.starts_with("mi-") => {
            ((*single).to_string(), query_region)
        }
        _ => {
            let host_from_conn = conn
                .map(|c| c.host.trim())
                .filter(|h| !h.is_empty() && !h.starts_with("ssm://"))
                .map(ToOwned::to_owned);
            let inst = host_from_conn.ok_or_else(|| {
                anyhow!("SSM URI '{trimmed}' is missing target instance ID (e.g. ssm://i-012345)")
            })?;
            (inst, query_region.or(cloud_region))
        }
    };

    Ok(SsmTarget {
        instance_id,
        region,
        profile,
    })
}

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
    ctrl_rx: mpsc::UnboundedReceiver<TransportControl>,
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
            let cfg = resolve_proxmox_config(conn, workspace)?;
            let (cmd_tx, mut out_rx) =
                proxmox_termproxy::connect_termproxy(&cfg, &target, cols, rows).await?;
            pump_proxmox(sessions, session_id, cmd_tx, &mut out_rx, ctrl_rx).await
        }
        TransportProtocol::Vmware => {
            let target = VmwareConsoleTarget::parse(host_uri)?;
            let cfg = resolve_vmware_config(conn, workspace)?;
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
    mut ctrl_rx: mpsc::UnboundedReceiver<TransportControl>,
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
    mut ctrl_rx: mpsc::UnboundedReceiver<TransportControl>,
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
    ctrl_rx: mpsc::UnboundedReceiver<TransportControl>,
) -> Result<()> {
    let cfg = AppConfig::load(None).unwrap_or_default();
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

async fn drive_ssm_pty(
    target: &SsmTarget,
    cols: u16,
    rows: u16,
    sessions: &SessionManager,
    session_id: Uuid,
    mut ctrl_rx: mpsc::UnboundedReceiver<TransportControl>,
) -> Result<()> {
    let cloud = CloudTransport::AwsSsm {
        region: target.region.clone(),
        profile: target.profile.clone(),
    };
    let (bin, hint) = cloud.required_binary();

    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .context("failed to open PTY for AWS SSM session")?;

    let mut cmd = CommandBuilder::new(bin);
    cmd.args(["ssm", "start-session", "--target", &target.instance_id]);
    if let Some(ref region) = target.region {
        cmd.args(["--region", region]);
    }
    if let Some(ref profile) = target.profile {
        cmd.args(["--profile", profile]);
    }

    let mut child = pair
        .slave
        .spawn_command(cmd)
        .with_context(|| format!("failed to launch '{bin}' ({hint})"))?;
    drop(pair.slave);

    let mut reader = pair.master.try_clone_reader()?;
    let writer = Arc::new(Mutex::new(pair.master.take_writer()?));
    let master = Arc::new(Mutex::new(pair.master));
    let (out_tx, mut out_rx) = mpsc::channel::<Vec<u8>>(128);

    std::thread::Builder::new()
        .name(format!("bssh-ssm-{session_id}"))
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
        .context("failed to spawn SSM PTY reader")?;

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
                    let _ = ssm_ws::encode_terminal_size(cols, rows, 0);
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

fn shell_single_quote(raw: &str) -> String {
    format!("'{}'", raw.replace('\'', "'\\''"))
}

async fn drive_remote_docker_pty(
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

fn resolve_proxmox_config(
    conn: Option<&Connection>,
    workspace: Option<&str>,
) -> Result<ProxmoxConfig> {
    if let Ok(cfg) = AppConfig::load(workspace.map(str::to_string))
        && let Ok(db) = Database::new(&cfg)
    {
        if let Some(source_id) = conn.and_then(|c| c.source_id)
            && let Ok(Some(src)) = db.source(&source_id.to_string())
            && src.kind == SourceKind::Proxmox
        {
            return ProxmoxConfig::from_source(&src);
        }
        if let Ok(sources) = db.list_sources()
            && let Some(found) = sources
                .into_iter()
                .find(|s| s.source.kind == SourceKind::Proxmox)
        {
            return ProxmoxConfig::from_source(&found.source);
        }
    }

    if let Ok(endpoint) = std::env::var("PVE_ENDPOINT") {
        let mut map = serde_json::Map::new();
        map.insert("endpoint".into(), serde_json::Value::String(endpoint));
        if let Ok(v) = std::env::var("PVE_TOKEN_ID") {
            map.insert("token_id".into(), serde_json::Value::String(v));
        }
        if let Ok(v) = std::env::var("PVE_TOKEN_SECRET") {
            map.insert("token_secret".into(), serde_json::Value::String(v));
        }
        if let Ok(v) = std::env::var("PVE_USER") {
            map.insert("username".into(), serde_json::Value::String(v));
        }
        if let Ok(v) = std::env::var("PVE_PASSWORD") {
            map.insert("password".into(), serde_json::Value::String(v));
        }
        let insecure = std::env::var("PVE_INSECURE_TLS").is_ok_and(|v| v == "1" || v == "true");
        map.insert("insecure_tls".into(), serde_json::Value::Bool(insecure));
        let env_source = Source::new(
            "env".to_string(),
            SourceKind::Proxmox,
            serde_json::Value::Object(map),
        );
        return ProxmoxConfig::from_source(&env_source);
    }

    bail!("no Proxmox source configured in inventory (or set PVE_ENDPOINT)")
}

fn resolve_vmware_config(
    conn: Option<&Connection>,
    workspace: Option<&str>,
) -> Result<VmwareConfig> {
    if let Ok(cfg) = AppConfig::load(workspace.map(str::to_string))
        && let Ok(db) = Database::new(&cfg)
    {
        if let Some(source_id) = conn.and_then(|c| c.source_id)
            && let Ok(Some(src)) = db.source(&source_id.to_string())
            && src.kind == SourceKind::Vmware
        {
            return VmwareConfig::from_source(&src);
        }
        if let Ok(sources) = db.list_sources()
            && let Some(found) = sources
                .into_iter()
                .find(|s| s.source.kind == SourceKind::Vmware)
        {
            return VmwareConfig::from_source(&found.source);
        }
    }

    if let (Ok(endpoint), Ok(username), Ok(password)) = (
        std::env::var("VSPHERE_ENDPOINT"),
        std::env::var("VSPHERE_USER"),
        std::env::var("VSPHERE_PASSWORD"),
    ) {
        let insecure = std::env::var("VSPHERE_INSECURE_TLS").is_ok_and(|v| v == "1" || v == "true");
        let env_source = Source::new(
            "env".to_string(),
            SourceKind::Vmware,
            serde_json::json!({
                "endpoint": endpoint,
                "username": username,
                "password": password,
                "insecure_tls": insecure,
            }),
        );
        return VmwareConfig::from_source(&env_source);
    }

    bail!("no VMware vSphere source configured in inventory (or set VSPHERE_ENDPOINT)")
}
