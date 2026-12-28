//! Proxmox VE out-of-band `termproxy` WebSocket VT console transport.
//!
//! URI syntax:
//! - `pve://<node>/node`
//! - `pve://<node>/lxc/<vmid>`
//! - `pve://<node>/qemu/<vmid>[?serial=serial0]`
//!
//! Wire framing protocol:
//! - Auth handshake line: `"{username}:{ticket}\n"` (expects `"OK"` prefix response)
//! - Input frame:         `"0:{byte_len}:{raw_bytes}"`
//! - Resize frame:        `"1:{cols}:{rows}:"`
//! - Keepalive frame:     `"2"`

use crate::services::inventory::proxmox::{ProxmoxAuth, ProxmoxConfig, PveGuestKind, authenticate};
use crate::services::inventory::tls;
use anyhow::{Context, Result, anyhow, bail};
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::{Connector, connect_async_tls_with_config};

/// Keepalive payload expected by Proxmox `termproxy`.
pub const KEEPALIVE_FRAME: &str = "2";

/// Interval for automatic WebSocket keepalive frames.
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(30);
const HTTP_TIMEOUT: Duration = Duration::from_secs(15);

/// Parsed Proxmox console URI target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxmoxConsoleTarget {
    pub node: String,
    pub kind: PveGuestKind,
    pub vmid: Option<u32>,
    pub serial: Option<String>,
}

impl ProxmoxConsoleTarget {
    /// Parse `pve://<node>/node` or `pve://<node>/<lxc|qemu>/<vmid>[?serial=<dev>]`.
    pub fn parse(raw: &str) -> Result<Self> {
        let s = raw.trim();
        let rest = s.strip_prefix("pve://").ok_or_else(|| {
            anyhow!("invalid Proxmox console URI '{s}': expected 'pve://' scheme")
        })?;
        let (path, query) = match rest.split_once('?') {
            Some((p, q)) => (p, Some(q)),
            None => (rest, None),
        };

        let mut parts = path.trim_matches('/').split('/');
        let node = parts
            .next()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .ok_or_else(|| anyhow!("Proxmox console URI '{s}' is missing node name"))?;
        let kind_str = parts.next().ok_or_else(|| {
            anyhow!("Proxmox console URI '{s}' is missing target kind (node|lxc|qemu)")
        })?;
        let kind = PveGuestKind::parse(kind_str).ok_or_else(|| {
            anyhow!(
                "Proxmox console URI '{s}' has invalid target kind '{kind_str}' (expected node, lxc, or qemu)"
            )
        })?;

        let vmid = match kind {
            PveGuestKind::Node => {
                if parts.next().is_some() {
                    bail!("unexpected trailing path segments in Proxmox node URI '{s}'");
                }
                None
            }
            PveGuestKind::Qemu | PveGuestKind::Lxc => {
                let vmid_str = parts
                    .next()
                    .ok_or_else(|| anyhow!("Proxmox console URI '{s}' is missing numeric vmid"))?;
                let parsed: u32 = vmid_str
                    .parse()
                    .with_context(|| format!("invalid Proxmox vmid '{vmid_str}' in '{s}'"))?;
                if parts.next().is_some() {
                    bail!("unexpected trailing path segments in Proxmox console URI '{s}'");
                }
                Some(parsed)
            }
        };

        let mut serial = None;
        if let Some(q) = query {
            for pair in q.split('&') {
                if let Some((k, v)) = pair.split_once('=')
                    && k == "serial"
                    && !v.trim().is_empty()
                {
                    serial = Some(v.trim().to_string());
                }
            }
        }

        Ok(Self {
            node: node.to_string(),
            kind,
            vmid,
            serial,
        })
    }

    /// Relative API path for requesting a `termproxy` ticket.
    pub fn termproxy_path(&self) -> String {
        match self.kind {
            PveGuestKind::Node => format!("nodes/{}/termproxy", self.node),
            PveGuestKind::Qemu | PveGuestKind::Lxc => {
                let vmid = self.vmid.expect("guest target carries vmid");
                format!("nodes/{}/{}/{vmid}/termproxy", self.node, self.kind)
            }
        }
    }

    /// Relative API path for opening the `vncwebsocket` stream.
    pub fn websocket_path(&self) -> String {
        match self.kind {
            PveGuestKind::Node => format!("nodes/{}/vncwebsocket", self.node),
            PveGuestKind::Qemu | PveGuestKind::Lxc => {
                let vmid = self.vmid.expect("guest target carries vmid");
                format!("nodes/{}/{}/{vmid}/vncwebsocket", self.node, self.kind)
            }
        }
    }

    fn display_path(&self) -> String {
        match self.kind {
            PveGuestKind::Node => format!("{}/node", self.node),
            PveGuestKind::Qemu | PveGuestKind::Lxc => {
                let vmid = self.vmid.expect("guest target carries vmid");
                format!("{}/{}/{vmid}", self.node, self.kind)
            }
        }
    }
}

/// Commands sent into an active Proxmox `termproxy` WebSocket session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TermproxyCommand {
    Input(Vec<u8>),
    Resize { cols: u16, rows: u16 },
    Keepalive,
    Close,
}

/// Ticket and port returned by `POST /api2/json/nodes/{...}/termproxy`.
#[derive(Clone)]
pub struct TermproxyTicket {
    pub user: String,
    pub ticket: String,
    pub port: u16,
}

impl std::fmt::Debug for TermproxyTicket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TermproxyTicket")
            .field("user", &self.user)
            .field("ticket", &"[REDACTED]")
            .field("port", &self.port)
            .finish()
    }
}

/// Build the initial `termproxy` auth handshake line: `"{username}:{ticket}\n"`.
pub fn format_auth_handshake(username: &str, ticket: &str) -> String {
    format!("{username}:{ticket}\n")
}

/// Validate the first server frame returned after sending the `termproxy` auth line.
pub fn validate_auth_response(response: &[u8]) -> Result<()> {
    let text = String::from_utf8_lossy(response);
    let trimmed = text.trim();
    if trimmed == "OK" || trimmed.starts_with("OK") {
        Ok(())
    } else {
        bail!("Proxmox termproxy rejected authentication: {trimmed}");
    }
}

/// Encode raw terminal bytes into a Proxmox `termproxy` input frame: `0:{len}:{data}`.
pub fn encode_input_frame(data: &[u8]) -> Vec<u8> {
    let header = format!("0:{}:", data.len());
    let mut out = Vec::with_capacity(header.len() + data.len());
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(data);
    out
}

/// Encode a terminal resize event into a Proxmox `termproxy` resize frame: `1:{cols}:{rows}:`.
pub fn encode_resize_frame(cols: u16, rows: u16) -> String {
    format!("1:{cols}:{rows}:")
}

/// Request a `termproxy` ticket and connect to its WebSocket stream.
///
/// Returns `(command_tx, output_rx)` channels bridged to the live VT console.
pub async fn connect_termproxy(
    cfg: &ProxmoxConfig,
    target: &ProxmoxConsoleTarget,
    initial_cols: u16,
    initial_rows: u16,
) -> Result<(mpsc::Sender<TermproxyCommand>, mpsc::Receiver<Vec<u8>>)> {
    let tls_policy = cfg.effective_tls_policy();
    let http = tls::build_http_client(&tls_policy, HTTP_TIMEOUT)?;
    let auth = authenticate(&http, cfg).await?;

    let ticket_url = format!("{}/api2/json/{}", cfg.base_url(), target.termproxy_path());
    let mut payload = serde_json::json!({});
    if let Some(ref serial) = target.serial
        && let Some(obj) = payload.as_object_mut()
    {
        obj.insert("serial".to_string(), Value::String(serial.clone()));
    }

    let resp = auth
        .apply(http.post(&ticket_url))
        .json(&payload)
        .send()
        .await
        .with_context(|| {
            format!(
                "failed to request Proxmox termproxy ticket for {}",
                target.display_path()
            )
        })?;
    let status = resp.status();
    if !status.is_success() {
        bail!("Proxmox termproxy ticket request failed with HTTP {status}");
    }

    let body: Value = resp
        .json()
        .await
        .context("invalid JSON in Proxmox termproxy response")?;
    let tp = parse_termproxy_ticket(&body)?;

    let ws_scheme = if cfg.base_url().starts_with("http://") {
        "ws"
    } else {
        "wss"
    };
    let host_port = cfg
        .base_url()
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/');
    let ws_url = format!(
        "{ws_scheme}://{host_port}/api2/json/{}?port={}&vncticket={}",
        target.websocket_path(),
        tp.port,
        percent_encode(&tp.ticket),
    );

    let mut request = ws_url
        .into_client_request()
        .context("failed to construct Proxmox WebSocket request")?;
    apply_ws_auth_header(&auth, request.headers_mut());

    let connector = if ws_scheme == "wss" {
        let rustls_cfg = tls::build_rustls_client_config(&tls_policy)
            .context("failed to build Proxmox WebSocket TLS configuration")?;
        Some(Connector::Rustls(Arc::new(rustls_cfg)))
    } else {
        None
    };

    let (mut ws_stream, _) = connect_async_tls_with_config(request, None, false, connector)
        .await
        .context("failed to establish Proxmox termproxy WebSocket connection")?;

    // Send auth handshake and verify server acknowledgement.
    let handshake = format_auth_handshake(&tp.user, &tp.ticket);
    ws_stream
        .send(Message::text(handshake))
        .await
        .context("failed to send Proxmox termproxy auth handshake")?;

    let first_msg = ws_stream
        .next()
        .await
        .ok_or_else(|| anyhow!("Proxmox termproxy closed before auth response"))?
        .context("error reading Proxmox termproxy auth response")?;
    match first_msg {
        Message::Text(text) => validate_auth_response(text.as_bytes())?,
        Message::Binary(bin) => validate_auth_response(&bin)?,
        other => bail!("unexpected Proxmox termproxy handshake frame: {other:?}"),
    }

    // Push initial terminal dimensions.
    ws_stream
        .send(Message::text(encode_resize_frame(
            initial_cols,
            initial_rows,
        )))
        .await
        .context("failed to send initial Proxmox terminal resize frame")?;

    let (cmd_tx, mut cmd_rx) = mpsc::channel::<TermproxyCommand>(128);
    let (out_tx, out_rx) = mpsc::channel::<Vec<u8>>(256);

    let (mut ws_sink, mut ws_source) = ws_stream.split();

    tokio::spawn(async move {
        let mut keepalive = tokio::time::interval(KEEPALIVE_INTERVAL);
        keepalive.tick().await;
        loop {
            tokio::select! {
                _ = keepalive.tick() => {
                    if ws_sink.send(Message::text(KEEPALIVE_FRAME)).await.is_err() {
                        break;
                    }
                }
                cmd = cmd_rx.recv() => {
                    match cmd {
                        Some(TermproxyCommand::Input(bytes)) => {
                            let frame = encode_input_frame(&bytes);
                            if ws_sink.send(Message::binary(frame)).await.is_err() {
                                break;
                            }
                        }
                        Some(TermproxyCommand::Resize { cols, rows }) => {
                            let frame = encode_resize_frame(cols, rows);
                            if ws_sink.send(Message::text(frame)).await.is_err() {
                                break;
                            }
                        }
                        Some(TermproxyCommand::Keepalive) => {
                            if ws_sink.send(Message::text(KEEPALIVE_FRAME)).await.is_err() {
                                break;
                            }
                        }
                        Some(TermproxyCommand::Close) | None => {
                            let _ = ws_sink.send(Message::Close(None)).await;
                            break;
                        }
                    }
                }
            }
        }
    });

    tokio::spawn(async move {
        while let Some(Ok(msg)) = ws_source.next().await {
            match msg {
                Message::Binary(bin) => {
                    if out_tx.send(bin.to_vec()).await.is_err() {
                        break;
                    }
                }
                Message::Text(text) => {
                    if out_tx.send(text.as_bytes().to_vec()).await.is_err() {
                        break;
                    }
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
    });

    Ok((cmd_tx, out_rx))
}

fn apply_ws_auth_header(
    auth: &ProxmoxAuth,
    headers: &mut tokio_tungstenite::tungstenite::http::HeaderMap,
) {
    match auth {
        ProxmoxAuth::ApiToken { header_value } => {
            if let Ok(val) = HeaderValue::from_str(header_value) {
                headers.insert("Authorization", val);
            }
        }
        ProxmoxAuth::Ticket { ticket, .. } => {
            if let Ok(val) = HeaderValue::from_str(&format!("PVEAuthCookie={ticket}")) {
                headers.insert("Cookie", val);
            }
        }
    }
}

fn parse_termproxy_ticket(value: &Value) -> Result<TermproxyTicket> {
    let data = value
        .get("data")
        .ok_or_else(|| anyhow!("Proxmox termproxy response missing 'data'"))?;
    let user = data
        .get("user")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("Proxmox termproxy response missing 'data.user'"))?;
    let ticket = data
        .get("ticket")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| anyhow!("Proxmox termproxy response missing 'data.ticket'"))?;
    let port_val = data
        .get("port")
        .ok_or_else(|| anyhow!("Proxmox termproxy response missing 'data.port'"))?;
    let port: u16 = port_val
        .as_u64()
        .and_then(|p| u16::try_from(p).ok())
        .or_else(|| port_val.as_str().and_then(|s| s.parse::<u16>().ok()))
        .ok_or_else(|| anyhow!("invalid 'data.port' in Proxmox termproxy response"))?;

    Ok(TermproxyTicket {
        user: user.to_string(),
        ticket: ticket.to_string(),
        port,
    })
}

fn percent_encode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() * 2);
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(HEX_UPPER[(byte >> 4) as usize] as char);
            out.push(HEX_UPPER[(byte & 0x0F) as usize] as char);
        }
    }
    out
}

const HEX_UPPER: &[u8; 16] = b"0123456789ABCDEF";

#[cfg(test)]
#[path = "proxmox_termproxy_tests.rs"]
mod tests;
