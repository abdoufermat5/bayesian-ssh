//! Proxmox VE out-of-band `termproxy` WebSocket VT console transport.
//!
//! URI syntax:
//! - `pve://<node>/lxc/<vmid>`
//! - `pve://<node>/qemu/<vmid>[?serial=serial0]`
//!
//! Wire framing protocol:
//! - Auth handshake line: `"{username}:{ticket}\n"` (expects `"OK"` prefix response)
//! - Input frame:         `"0:{byte_len}:{raw_bytes}"`
//! - Resize frame:        `"1:{cols}:{rows}:"`
//! - Keepalive frame:     `"2"`

use crate::services::inventory::proxmox::{
    ProxmoxConfig, PveGuestKind, authenticate, build_http_client,
};
use anyhow::{Context, Result, anyhow, bail};
use futures_util::{SinkExt, StreamExt};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, Error as RustlsError, SignatureScheme};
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

/// Parsed Proxmox console URI target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxmoxConsoleTarget {
    pub node: String,
    pub kind: PveGuestKind,
    pub vmid: u32,
    pub serial: Option<String>,
}

impl ProxmoxConsoleTarget {
    /// Parse `pve://<node>/<lxc|qemu>/<vmid>[?serial=<dev>]`.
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
        let kind_str = parts
            .next()
            .ok_or_else(|| anyhow!("Proxmox console URI '{s}' is missing guest kind (lxc|qemu)"))?;
        let kind = PveGuestKind::parse(kind_str).ok_or_else(|| {
            anyhow!("Proxmox console URI '{s}' has invalid guest kind '{kind_str}' (expected lxc or qemu)")
        })?;
        let vmid_str = parts
            .next()
            .ok_or_else(|| anyhow!("Proxmox console URI '{s}' is missing numeric vmid"))?;
        let vmid: u32 = vmid_str
            .parse()
            .with_context(|| format!("invalid Proxmox vmid '{vmid_str}' in '{s}'"))?;
        if parts.next().is_some() {
            bail!("unexpected trailing path segments in Proxmox console URI '{s}'");
        }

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
}

/// Commands sent into an active Proxmox `termproxy` WebSocket session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TermproxyCommand {
    Input(Vec<u8>),
    Resize { cols: u16, rows: u16 },
    Keepalive,
    Close,
}

/// Ticket and port returned by `POST /api2/json/nodes/{node}/{kind}/{vmid}/termproxy`.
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
    let http = build_http_client(cfg.insecure_tls)?;
    let auth = authenticate(&http, cfg).await?;

    let ticket_url = format!(
        "{}/api2/json/nodes/{}/{}/{}/termproxy",
        cfg.base_url(),
        target.node,
        target.kind,
        target.vmid
    );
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
                "failed to request Proxmox termproxy ticket for {}/{}/{}",
                target.node, target.kind, target.vmid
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
        "{ws_scheme}://{host_port}/api2/json/nodes/{}/{}/{}/vncwebsocket?port={}&vncticket={}",
        target.node,
        target.kind,
        target.vmid,
        tp.port,
        percent_encode(&tp.ticket),
    );

    let mut request = ws_url
        .into_client_request()
        .context("failed to construct Proxmox WebSocket request")?;
    if let Some(header_val) = match (&cfg.token_id, &cfg.token_secret) {
        (Some(id), Some(secret)) => {
            HeaderValue::from_str(&format!("PVEAPIToken={id}={secret}")).ok()
        }
        _ => None,
    } {
        request.headers_mut().insert("Authorization", header_val);
    }

    let connector = if ws_scheme == "wss" && cfg.insecure_tls {
        Some(build_insecure_rustls_connector()?)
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

fn build_insecure_rustls_connector() -> Result<Connector> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let cfg = rustls::ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AcceptAnyServerCert))
        .with_no_client_auth();
    Ok(Connector::Rustls(Arc::new(cfg)))
}

#[derive(Debug)]
struct AcceptAnyServerCert;

impl ServerCertVerifier for AcceptAnyServerCert {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, RustlsError> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, RustlsError> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, RustlsError> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        rustls::crypto::ring::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lxc_and_qemu_uris() {
        let lxc = ProxmoxConsoleTarget::parse("pve://node01/lxc/104").expect("lxc uri");
        assert_eq!(lxc.node, "node01");
        assert_eq!(lxc.kind, PveGuestKind::Lxc);
        assert_eq!(lxc.vmid, 104);
        assert_eq!(lxc.serial, None);

        let qemu =
            ProxmoxConsoleTarget::parse("pve://node01/qemu/201?serial=serial0").expect("qemu uri");
        assert_eq!(qemu.node, "node01");
        assert_eq!(qemu.kind, PveGuestKind::Qemu);
        assert_eq!(qemu.vmid, 201);
        assert_eq!(qemu.serial.as_deref(), Some("serial0"));
    }

    #[test]
    fn rejects_invalid_uris() {
        assert!(ProxmoxConsoleTarget::parse("ssh://node01/lxc/104").is_err());
        assert!(ProxmoxConsoleTarget::parse("pve://node01/vbox/104").is_err());
        assert!(ProxmoxConsoleTarget::parse("pve://node01/qemu/notanumber").is_err());
        assert!(ProxmoxConsoleTarget::parse("pve://node01/qemu").is_err());
    }

    #[test]
    fn encodes_input_resize_and_keepalive_frames() {
        let input = encode_input_frame(b"ls -la\n");
        assert_eq!(input, b"0:7:ls -la\n");

        let binary_input = encode_input_frame(&[0x1b, b'[', b'A']);
        assert_eq!(binary_input, b"0:3:\x1b[A");

        assert_eq!(encode_resize_frame(120, 40), "1:120:40:");
        assert_eq!(KEEPALIVE_FRAME, "2");
    }

    #[test]
    fn formats_and_validates_auth_handshake() {
        assert_eq!(
            format_auth_handshake("root@pam", "PVEVNC:abc=="),
            "root@pam:PVEVNC:abc==\n"
        );
        assert!(validate_auth_response(b"OK").is_ok());
        assert!(validate_auth_response(b"OK\n").is_ok());
        assert!(validate_auth_response(b"ERR invalid ticket").is_err());
    }

    #[test]
    fn parses_termproxy_ticket_string_or_int_port() {
        let json_str_port = serde_json::json!({
            "data": { "user": "root@pam", "ticket": "PVEVNC:xyz", "port": "5900" }
        });
        let tp = parse_termproxy_ticket(&json_str_port).expect("ticket");
        assert_eq!(tp.user, "root@pam");
        assert_eq!(tp.port, 5900);
        assert!(!format!("{tp:?}").contains("PVEVNC:xyz"));

        let json_num_port = serde_json::json!({
            "data": { "user": "root@pam", "ticket": "PVEVNC:123", "port": 5901 }
        });
        let tp2 = parse_termproxy_ticket(&json_num_port).expect("ticket");
        assert_eq!(tp2.port, 5901);
    }
}
