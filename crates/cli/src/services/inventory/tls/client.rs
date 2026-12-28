use super::verifier::{
    AcceptAnyServerCert, CapturingServerCertVerifier, PinnedFingerprintVerifier,
};
use super::{HEX_LOWER, PEM_CERT_BEGIN, PEM_CERT_END, SYSTEM_CA_BUNDLE_PATHS, TlsPolicy};
use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, ClientConnection, RootCertStore};
use sha2::{Digest, Sha256};
use std::net::ToSocketAddrs;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Build a [`rustls::ClientConfig`] honoring `policy` for WebSocket or raw TLS use.
pub fn build_rustls_client_config(policy: &TlsPolicy) -> Result<ClientConfig> {
    let _ = rustls::crypto::ring::default_provider().install_default();

    let cfg = match policy {
        TlsPolicy::Verify => {
            let roots = load_system_root_store()?;
            ClientConfig::builder()
                .with_root_certificates(roots)
                .with_no_client_auth()
        }
        TlsPolicy::CustomCa(path) => {
            let pem = std::fs::read_to_string(path)
                .with_context(|| format!("read custom CA certificate '{}'", path.display()))?;
            let certs = parse_pem_certificates(&pem)
                .with_context(|| format!("parse custom CA certificate '{}'", path.display()))?;
            let mut roots = RootCertStore::empty();
            let (added, ignored) = roots.add_parsable_certificates(certs);
            if added == 0 {
                bail!(
                    "no valid CA certificates could be loaded from '{}' ({ignored} ignored)",
                    path.display()
                );
            }
            ClientConfig::builder()
                .with_root_certificates(roots)
                .with_no_client_auth()
        }
        TlsPolicy::PinFingerprint(raw_fp) => {
            let expected_hex = TlsPolicy::normalize_fingerprint(raw_fp)?;
            let expected_bytes = decode_hex32(&expected_hex)?;
            ClientConfig::builder()
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(PinnedFingerprintVerifier {
                    expected_sha256: expected_bytes,
                }))
                .with_no_client_auth()
        }
        TlsPolicy::Insecure => ClientConfig::builder()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AcceptAnyServerCert))
            .with_no_client_auth(),
    };

    Ok(cfg)
}

/// Build a [`reqwest::Client`] honoring `policy` and `timeout`.
pub fn build_http_client(policy: &TlsPolicy, timeout: Duration) -> Result<reqwest::Client> {
    let _ = rustls::crypto::ring::default_provider().install_default();

    let builder = match policy {
        TlsPolicy::Verify => reqwest::Client::builder().timeout(timeout),
        TlsPolicy::CustomCa(_) | TlsPolicy::PinFingerprint(_) | TlsPolicy::Insecure => {
            let tls_cfg = build_rustls_client_config(policy)?;
            reqwest::Client::builder()
                .timeout(timeout)
                .tls_backend_preconfigured(tls_cfg)
        }
    };

    builder.build().context("failed to build HTTP client")
}

/// Connect to `endpoint` via TCP+TLS, capture the peer's leaf DER certificate
/// without trusting it, and return its lowercase 64-char SHA-256 hex digest.
///
/// Useful for "Test & Discover" flows that offer one-click TOFU certificate pinning.
pub async fn probe_server_cert_fingerprint(endpoint: &str, timeout: Duration) -> Result<String> {
    let (host, port) = parse_host_and_port(endpoint)?;
    let server_name = ServerName::try_from(host.clone())
        .map_err(|_| anyhow!("invalid TLS server name '{host}'"))?;

    let handle =
        tokio::task::spawn_blocking(move || probe_blocking(&host, port, server_name, timeout));

    tokio::time::timeout(timeout, handle)
        .await
        .map_err(|_| anyhow!("TLS fingerprint probe timed out after {timeout:?}"))?
        .map_err(|err| anyhow!("TLS fingerprint probe task panicked: {err}"))?
}

fn probe_blocking(
    host: &str,
    port: u16,
    server_name: ServerName<'static>,
    timeout: Duration,
) -> Result<String> {
    let _ = rustls::crypto::ring::default_provider().install_default();

    let addrs: Vec<_> = (host, port)
        .to_socket_addrs()
        .with_context(|| format!("resolve '{host}:{port}'"))?
        .collect();
    if addrs.is_empty() {
        bail!("DNS resolution returned no addresses for '{host}:{port}'");
    }

    let mut last_err = None;
    let mut tcp = None;
    for addr in addrs {
        match std::net::TcpStream::connect_timeout(&addr, timeout) {
            Ok(stream) => {
                tcp = Some(stream);
                break;
            }
            Err(err) => last_err = Some(err),
        }
    }
    let mut tcp = tcp.ok_or_else(|| {
        anyhow!(
            "failed to connect to '{host}:{port}': {}",
            last_err
                .map(|e| e.to_string())
                .unwrap_or_else(|| "no reachable address".to_owned())
        )
    })?;

    let _ = tcp.set_read_timeout(Some(timeout));
    let _ = tcp.set_write_timeout(Some(timeout));

    let captured = Arc::new(Mutex::new(None));
    let cfg = ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(CapturingServerCertVerifier {
            fingerprint: Arc::clone(&captured),
        }))
        .with_no_client_auth();

    let mut conn = ClientConnection::new(Arc::new(cfg), server_name)
        .context("initialize rustls client connection")?;
    let io_result = conn.complete_io(&mut tcp);

    let fp = captured
        .lock()
        .expect("certificate capture lock poisoned")
        .take();
    if let Some(hex) = fp {
        return Ok(hex);
    }

    match io_result {
        Ok(_) => bail!("TLS handshake with '{host}:{port}' completed without a leaf certificate"),
        Err(err) => Err(err).with_context(|| format!("TLS handshake with '{host}:{port}' failed")),
    }
}

pub(super) fn parse_host_and_port(endpoint: &str) -> Result<(String, u16)> {
    let trimmed = endpoint.trim();
    if trimmed.is_empty() {
        bail!("TLS endpoint cannot be empty");
    }
    let candidate = if trimmed.contains("://") {
        trimmed.to_owned()
    } else {
        format!("https://{trimmed}")
    };
    let url = reqwest::Url::parse(&candidate)
        .with_context(|| format!("invalid TLS endpoint URL '{endpoint}'"))?;
    let raw_host = url
        .host_str()
        .ok_or_else(|| anyhow!("TLS endpoint '{endpoint}' has no host"))?;
    // reqwest::Url wraps IPv6 literals in brackets; strip them for ServerName and ToSocketAddrs.
    let host = raw_host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(raw_host)
        .to_owned();
    let port = url.port_or_known_default().unwrap_or(443);
    Ok((host, port))
}

fn load_system_root_store() -> Result<RootCertStore> {
    let mut roots = RootCertStore::empty();

    if let Ok(env_file) = std::env::var("SSL_CERT_FILE")
        && !env_file.trim().is_empty()
        && let Ok(pem) = std::fs::read_to_string(env_file.trim())
        && let Ok(certs) = parse_pem_certificates(&pem)
    {
        roots.add_parsable_certificates(certs);
    }

    for path in SYSTEM_CA_BUNDLE_PATHS {
        if let Ok(pem) = std::fs::read_to_string(path)
            && let Ok(certs) = parse_pem_certificates(&pem)
        {
            roots.add_parsable_certificates(certs);
            if !roots.is_empty() {
                break;
            }
        }
    }

    if roots.is_empty() {
        bail!("no system CA certificate bundle found; configure tls_mode 'custom_ca' or 'pin'");
    }
    Ok(roots)
}

pub(super) fn parse_pem_certificates(pem: &str) -> Result<Vec<CertificateDer<'static>>> {
    let mut certs = Vec::new();
    let mut rest = pem;

    while let Some(begin_idx) = rest.find(PEM_CERT_BEGIN) {
        let after_begin = &rest[begin_idx + PEM_CERT_BEGIN.len()..];
        let Some(end_idx) = after_begin.find(PEM_CERT_END) else {
            bail!("unterminated PEM certificate block");
        };
        let b64_body: String = after_begin[..end_idx]
            .chars()
            .filter(|c| !c.is_ascii_whitespace())
            .collect();
        let der = BASE64_STANDARD
            .decode(b64_body.as_bytes())
            .context("invalid base64 in PEM certificate block")?;
        certs.push(CertificateDer::from(der));
        rest = &after_begin[end_idx + PEM_CERT_END.len()..];
    }

    if certs.is_empty() {
        bail!("no PEM CERTIFICATE blocks found");
    }
    Ok(certs)
}

pub(super) fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let digest = Sha256::digest(data);
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

pub(super) fn bytes_to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX_LOWER[(b >> 4) as usize] as char);
        out.push(HEX_LOWER[(b & 0x0f) as usize] as char);
    }
    out
}

pub(super) fn decode_hex32(hex64: &str) -> Result<[u8; 32]> {
    if hex64.len() != 64 {
        bail!("expected 64 hex chars, got {}", hex64.len());
    }
    let mut out = [0u8; 32];
    for (dst, pair) in out
        .iter_mut()
        .zip(hex64.as_bytes().as_chunks::<2>().0.iter())
    {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        *dst = (hi << 4) | lo;
    }
    Ok(out)
}

fn hex_nibble(byte: u8) -> Result<u8> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        other => bail!("invalid hex byte 0x{other:02x}"),
    }
}

pub(super) fn constant_time_eq_32(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}
