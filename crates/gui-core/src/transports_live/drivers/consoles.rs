use std::io::{Read, Write};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, anyhow, bail};
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::database::Database;
use bayesian_ssh::models::{Connection, Source, SourceKind};
use bayesian_ssh::services::inventory::proxmox::ProxmoxConfig;
use bayesian_ssh::services::inventory::vmware::VmwareConfig;
use bayesian_ssh::services::transport::cloud::CloudTransport;
use bayesian_ssh::services::transport::ssm_ws;
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::terminal::SessionManager;
use crate::transports_live::TransportControl;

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

pub(super) async fn drive_ssm_pty(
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

pub(super) fn resolve_proxmox_config(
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

pub(super) fn resolve_vmware_config(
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
