//! VMware vSphere / vCenter out-of-band console transport (Serial-over-TCP & WebMKS).
//!
//! URI syntax:
//! - `vsphere://<host>/<vm-id>` (defaults to `serial` mode)
//! - `vsphere://<host>/<vm-id>?mode=serial`
//! - `vsphere://<host>/<vm-id>?mode=webmks`

use crate::services::inventory::vmware::{
    SESSION_HEADER, VmwareConfig, build_http_client, create_session,
};
use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;
use std::fmt;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;

/// Out-of-band console mode for a VMware VM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VmwareConsoleMode {
    Serial,
    WebMks,
}

/// Parsed `vsphere://<host>/<vm>[?mode=serial|webmks]` target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VmwareConsoleTarget {
    pub host: String,
    pub vm_id: String,
    pub mode: VmwareConsoleMode,
}

impl VmwareConsoleTarget {
    pub fn parse(raw: &str) -> Result<Self> {
        let s = raw.trim();
        let rest = s.strip_prefix("vsphere://").ok_or_else(|| {
            anyhow!("invalid VMware console URI '{s}': expected 'vsphere://' scheme")
        })?;
        let (path, query) = match rest.split_once('?') {
            Some((p, q)) => (p, Some(q)),
            None => (rest, None),
        };

        let mut parts = path.trim_matches('/').split('/');
        let host = parts
            .next()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .ok_or_else(|| anyhow!("VMware console URI '{s}' is missing vCenter host"))?;
        let vm_id = parts
            .next()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .ok_or_else(|| anyhow!("VMware console URI '{s}' is missing VM ID"))?;
        if parts.next().is_some() {
            bail!("unexpected trailing path segments in VMware console URI '{s}'");
        }

        let mut mode = VmwareConsoleMode::Serial;
        if let Some(q) = query {
            for pair in q.split('&') {
                if let Some((k, v)) = pair.split_once('=')
                    && k == "mode"
                {
                    mode = match v.trim().to_ascii_lowercase().as_str() {
                        "serial" => VmwareConsoleMode::Serial,
                        "webmks" | "mks" => VmwareConsoleMode::WebMks,
                        other => bail!(
                            "unsupported VMware console mode '{other}' (expected serial or webmks)"
                        ),
                    };
                }
            }
        }

        Ok(Self {
            host: host.to_string(),
            vm_id: vm_id.to_string(),
            mode,
        })
    }
}

/// Discovered network serial port endpoint (`telnet://` or `tcp://`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SerialPortEndpoint {
    pub id: String,
    pub uri: String,
    pub host: String,
    pub port: u16,
}

/// Acquired WebMKS console ticket for graphical/keyboard fallback.
#[derive(Clone, PartialEq, Eq)]
pub struct WebMksTicket {
    pub ticket: String,
    pub host: String,
    pub port: u16,
    pub wss_url: String,
}

impl fmt::Debug for WebMksTicket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebMksTicket")
            .field("ticket", &"[REDACTED]")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("wss_url", &"[REDACTED]")
            .finish()
    }
}

/// Discover network-backed serial ports via `GET /api/vcenter/vm/{vm}/hardware/serial-ports`.
pub async fn discover_serial_ports(
    cfg: &VmwareConfig,
    vm_id: &str,
) -> Result<Vec<SerialPortEndpoint>> {
    let client = build_http_client(cfg.insecure_tls)?;
    let session = create_session(&client, cfg).await?;

    let url = format!(
        "{}/api/vcenter/vm/{vm_id}/hardware/serial-ports",
        cfg.base_url()
    );
    let resp = client
        .get(&url)
        .header(SESSION_HEADER, &session)
        .send()
        .await
        .with_context(|| format!("failed to query serial ports for {vm_id}"))?;
    let status = resp.status();
    if !status.is_success() {
        bail!("vCenter serial-ports query failed with HTTP {status}");
    }
    let body: Value = resp
        .json()
        .await
        .context("invalid JSON in vCenter serial-ports response")?;
    Ok(parse_serial_ports(&body))
}

/// Parse `GET /api/vcenter/vm/{vm}/hardware/serial-ports` responses (bare array or `{"value": [...]}`).
pub fn parse_serial_ports(value: &Value) -> Vec<SerialPortEndpoint> {
    let items = value
        .as_array()
        .or_else(|| value.get("value").and_then(Value::as_array));
    let Some(items) = items else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for item in items {
        let id = item
            .get("serial_port")
            .and_then(Value::as_str)
            .unwrap_or("serial")
            .to_string();
        let raw_uri = item
            .pointer("/backing/network_location")
            .or_else(|| item.pointer("/backing/pipe"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        if let Some((host, port)) = parse_serial_uri(raw_uri) {
            out.push(SerialPortEndpoint {
                id,
                uri: raw_uri.to_string(),
                host,
                port,
            });
        }
    }
    out
}

fn parse_serial_uri(raw: &str) -> Option<(String, u16)> {
    let rest = raw
        .strip_prefix("telnet://")
        .or_else(|| raw.strip_prefix("tcp://"))
        .or_else(|| raw.strip_prefix("vspc://"))?;
    let trimmed = rest.trim_end_matches('/');
    let (host, port_str) = trimmed.rsplit_once(':')?;
    let host = host.trim_matches(['[', ']']);
    if host.is_empty() {
        return None;
    }
    let port: u16 = port_str.parse().ok()?;
    Some((host.to_string(), port))
}

/// Connect to a VMware network serial console over TCP and return raw VT I/O channels.
pub async fn connect_serial_console(
    endpoint: &SerialPortEndpoint,
) -> Result<(mpsc::Sender<Vec<u8>>, mpsc::Receiver<Vec<u8>>)> {
    let addr = format!("{}:{}", endpoint.host, endpoint.port);
    let stream = TcpStream::connect(&addr)
        .await
        .with_context(|| format!("failed to connect to VMware serial console at {addr}"))?;
    let (mut reader, mut writer) = stream.into_split();

    let (input_tx, mut input_rx) = mpsc::channel::<Vec<u8>>(128);
    let (output_tx, output_rx) = mpsc::channel::<Vec<u8>>(256);

    tokio::spawn(async move {
        while let Some(bytes) = input_rx.recv().await {
            if writer.write_all(&bytes).await.is_err() {
                break;
            }
        }
    });

    tokio::spawn(async move {
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if output_tx.send(buf[..n].to_vec()).await.is_err() {
                        break;
                    }
                }
            }
        }
    });

    Ok((input_tx, output_rx))
}

/// Request a WebMKS ticket via `POST /api/vcenter/vm/{vm}/console/tickets`.
pub async fn request_webmks_ticket(cfg: &VmwareConfig, vm_id: &str) -> Result<WebMksTicket> {
    let client = build_http_client(cfg.insecure_tls)?;
    let session = create_session(&client, cfg).await?;

    let url = format!("{}/api/vcenter/vm/{vm_id}/console/tickets", cfg.base_url());
    let resp = client
        .post(&url)
        .header(SESSION_HEADER, &session)
        .json(&serde_json::json!({ "type": "WEBMKS" }))
        .send()
        .await
        .with_context(|| format!("failed to request WebMKS ticket for {vm_id}"))?;
    let status = resp.status();
    if !status.is_success() {
        bail!("vCenter WebMKS ticket request failed with HTTP {status}");
    }
    let body: Value = resp
        .json()
        .await
        .context("invalid JSON in vCenter WebMKS ticket response")?;
    parse_webmks_ticket(&body)
}

/// Parse a `POST /api/vcenter/vm/{vm}/console/tickets` WebMKS response.
pub fn parse_webmks_ticket(value: &Value) -> Result<WebMksTicket> {
    let obj = value.get("value").unwrap_or(value);
    let ticket = obj
        .get("ticket")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("WebMKS ticket response missing 'ticket'"))?;
    let host = obj
        .get("host")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("WebMKS ticket response missing 'host'"))?;
    let port = obj
        .get("port")
        .and_then(Value::as_u64)
        .and_then(|p| u16::try_from(p).ok())
        .unwrap_or(443);

    let wss_url = format!("wss://{host}:{port}/ticket/{ticket}");
    Ok(WebMksTicket {
        ticket: ticket.to_string(),
        host: host.to_string(),
        port,
        wss_url,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_vsphere_console_uris() {
        let default_mode =
            VmwareConsoleTarget::parse("vsphere://vc01.local/vm-42").expect("default mode");
        assert_eq!(default_mode.host, "vc01.local");
        assert_eq!(default_mode.vm_id, "vm-42");
        assert_eq!(default_mode.mode, VmwareConsoleMode::Serial);

        let serial = VmwareConsoleTarget::parse("vsphere://vc01.local/vm-42?mode=serial")
            .expect("serial mode");
        assert_eq!(serial.mode, VmwareConsoleMode::Serial);

        let webmks = VmwareConsoleTarget::parse("vsphere://vc01.local:443/vm-99?mode=webmks")
            .expect("webmks mode");
        assert_eq!(webmks.host, "vc01.local:443");
        assert_eq!(webmks.vm_id, "vm-99");
        assert_eq!(webmks.mode, VmwareConsoleMode::WebMks);

        assert!(VmwareConsoleTarget::parse("vsphere://vc01.local/vm-42?mode=rdp").is_err());
        assert!(VmwareConsoleTarget::parse("pve://node/qemu/100").is_err());
    }

    #[test]
    fn parses_serial_ports_json() {
        let json = serde_json::json!([
            {
                "serial_port": "1000",
                "backing": {
                    "type": "NETWORK_SERVER",
                    "network_location": "telnet://esxi01.local:7001"
                }
            },
            {
                "serial_port": "1001",
                "backing": {
                    "type": "NETWORK_CLIENT",
                    "network_location": "tcp://[::1]:7002"
                }
            },
            {
                "serial_port": "1002",
                "backing": {
                    "type": "FILE",
                    "file": "[ds1] vm/serial.log"
                }
            }
        ]);

        let ports = parse_serial_ports(&json);
        assert_eq!(ports.len(), 2);
        assert_eq!(ports[0].host, "esxi01.local");
        assert_eq!(ports[0].port, 7001);
        assert_eq!(ports[1].host, "::1");
        assert_eq!(ports[1].port, 7002);
    }

    #[test]
    fn parses_webmks_ticket_and_redacts_debug() {
        let json = serde_json::json!({
            "ticket": "secret-ticket-token",
            "host": "esxi01.local",
            "port": 443
        });
        let ticket = parse_webmks_ticket(&json).expect("ticket");
        assert_eq!(ticket.host, "esxi01.local");
        assert_eq!(ticket.port, 443);
        assert_eq!(
            ticket.wss_url,
            "wss://esxi01.local:443/ticket/secret-ticket-token"
        );
        let debug_str = format!("{ticket:?}");
        assert!(!debug_str.contains("secret-ticket-token"));
        assert!(debug_str.contains("[REDACTED]"));
    }
}
