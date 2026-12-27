//! Unified TLS policy for REST (`reqwest`) and WebSocket (`rustls`) clients.
//!
//! Supports four explicit verification modes:
//! - [`TlsPolicy::Verify`]: standard system root certificate verification.
//! - [`TlsPolicy::CustomCa`]: trust a user-supplied PEM CA certificate bundle.
//! - [`TlsPolicy::PinFingerprint`]: pin the peer leaf certificate's SHA-256
//!   digest while still verifying the TLS handshake signature.
//! - [`TlsPolicy::Insecure`]: accept any server certificate (explicit opt-in).

use std::net::ToSocketAddrs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{
    ClientConfig, ClientConnection, DigitallySignedStruct, Error as RustlsError, RootCertStore,
    SignatureScheme,
};
use sha2::{Digest, Sha256};

use super::{config_bool, config_str, expand_tilde};

const PEM_CERT_BEGIN: &str = "-----BEGIN CERTIFICATE-----";
const PEM_CERT_END: &str = "-----END CERTIFICATE-----";
const HEX_LOWER: &[u8; 16] = b"0123456789abcdef";

const SYSTEM_CA_BUNDLE_PATHS: &[&str] = &[
    "/etc/ssl/certs/ca-certificates.crt",
    "/etc/pki/tls/certs/ca-bundle.crt",
    "/etc/ssl/ca-bundle.pem",
    "/etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem",
    "/etc/ssl/certs/ca-bundle.crt",
    "/etc/ssl/cert.pem",
    "/System/Library/OpenSSL/certs/cert.pem",
];

/// Verification policy applied to outbound HTTPS and WSS connections.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum TlsPolicy {
    /// Verify the server certificate against system root CAs.
    #[default]
    Verify,
    /// Verify the server certificate against a custom PEM CA bundle.
    CustomCa(PathBuf),
    /// Pin the peer leaf certificate DER SHA-256 fingerprint (lowercase 64-hex).
    PinFingerprint(String),
    /// Disable server certificate verification (opt-in only).
    Insecure,
}

impl TlsPolicy {
    /// Build a [`TlsPolicy`] from a source's JSON config object.
    ///
    /// Recognized keys:
    /// - `tls_mode`: `"verify"` | `"custom_ca"` | `"pin"` | `"insecure"`
    /// - `ca_cert` or `ca_cert_path`: PEM CA bundle path (`~/` expanded)
    /// - `cert_fingerprint`: SHA-256 leaf fingerprint (`AA:BB:...`, `sha256:...`, or 64-hex)
    /// - `insecure_tls`: legacy boolean fallback mapping to [`TlsPolicy::Insecure`]
    pub fn from_config(config: &serde_json::Value) -> Result<Self> {
        let ca_path = config_str(config, "ca_cert")
            .or_else(|| config_str(config, "ca_cert_path"))
            .map(|p| expand_tilde(&p));
        let fingerprint = config_str(config, "cert_fingerprint");
        let insecure_legacy = config_bool(config, "insecure_tls");

        if let Some(mode) = config_str(config, "tls_mode") {
            return match mode.trim().to_ascii_lowercase().as_str() {
                "verify" => Ok(Self::Verify),
                "custom_ca" => {
                    let path = ca_path.ok_or_else(|| {
                        anyhow!("tls_mode 'custom_ca' requires 'ca_cert' or 'ca_cert_path'")
                    })?;
                    Ok(Self::CustomCa(path))
                }
                "pin" | "pin_fingerprint" => {
                    let fp = fingerprint
                        .ok_or_else(|| anyhow!("tls_mode 'pin' requires 'cert_fingerprint'"))?;
                    Ok(Self::PinFingerprint(Self::normalize_fingerprint(&fp)?))
                }
                "insecure" => Ok(Self::Insecure),
                other => bail!(
                    "unsupported tls_mode '{other}'; expected verify, custom_ca, pin, or insecure"
                ),
            };
        }

        if insecure_legacy {
            return Ok(Self::Insecure);
        }
        if let Some(fp) = fingerprint {
            return Ok(Self::PinFingerprint(Self::normalize_fingerprint(&fp)?));
        }
        if let Some(path) = ca_path {
            return Ok(Self::CustomCa(path));
        }
        Ok(Self::Verify)
    }

    /// Normalize a SHA-256 fingerprint into 64 lowercase hexadecimal characters.
    ///
    /// Accepts optional `sha256:` prefix (case-insensitive), colon/space/hyphen
    /// separators, and upper or lowercase hex digits.
    pub fn normalize_fingerprint(raw: &str) -> Result<String> {
        let trimmed = raw.trim();
        let stripped = if trimmed.len() >= 7 && trimmed[..7].eq_ignore_ascii_case("sha256:") {
            &trimmed[7..]
        } else {
            trimmed
        };

        let mut out = String::with_capacity(64);
        for ch in stripped.chars() {
            match ch {
                ':' | ' ' | '\t' | '-' => continue,
                c if c.is_ascii_hexdigit() => out.push(c.to_ascii_lowercase()),
                other => bail!("invalid character '{other}' in SHA-256 certificate fingerprint"),
            }
        }

        if out.len() != 64 {
            bail!(
                "invalid SHA-256 certificate fingerprint: expected 64 hex chars, got {}",
                out.len()
            );
        }
        Ok(out)
    }

    /// Format a SHA-256 hex fingerprint as uppercase colon-separated byte pairs
    /// (`AA:BB:CC:...`) for display.
    #[must_use]
    pub fn format_fingerprint(hex64: &str) -> String {
        let normalized = Self::normalize_fingerprint(hex64).unwrap_or_else(|_| {
            hex64
                .chars()
                .filter(|c| c.is_ascii_hexdigit())
                .map(|c| c.to_ascii_lowercase())
                .collect()
        });
        let upper = normalized.to_ascii_uppercase();
        if upper.len() < 2 || !upper.len().is_multiple_of(2) {
            return upper;
        }
        let mut out = String::with_capacity(upper.len() + upper.len() / 2 - 1);
        for (i, chunk) in upper.as_bytes().as_chunks::<2>().0.iter().enumerate() {
            if i > 0 {
                out.push(':');
            }
            out.push(chunk[0] as char);
            out.push(chunk[1] as char);
        }
        out
    }

    /// Whether this policy disables certificate verification entirely.
    #[must_use]
    pub fn is_insecure(&self) -> bool {
        matches!(self, Self::Insecure)
    }
}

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

fn parse_host_and_port(endpoint: &str) -> Result<(String, u16)> {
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

fn parse_pem_certificates(pem: &str) -> Result<Vec<CertificateDer<'static>>> {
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

fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let digest = Sha256::digest(data);
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX_LOWER[(b >> 4) as usize] as char);
        out.push(HEX_LOWER[(b & 0x0f) as usize] as char);
    }
    out
}

fn decode_hex32(hex64: &str) -> Result<[u8; 32]> {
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

fn constant_time_eq_32(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[derive(Debug)]
struct PinnedFingerprintVerifier {
    expected_sha256: [u8; 32],
}

impl ServerCertVerifier for PinnedFingerprintVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, RustlsError> {
        let actual = sha256_bytes(end_entity.as_ref());
        if constant_time_eq_32(&actual, &self.expected_sha256) {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(RustlsError::General(format!(
                "server certificate SHA-256 fingerprint mismatch: got {}, expected {}",
                bytes_to_hex(&actual),
                bytes_to_hex(&self.expected_sha256)
            )))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, RustlsError> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &rustls::crypto::ring::default_provider().signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, RustlsError> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &rustls::crypto::ring::default_provider().signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        rustls::crypto::ring::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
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

#[derive(Debug)]
struct CapturingServerCertVerifier {
    fingerprint: Arc<Mutex<Option<String>>>,
}

impl ServerCertVerifier for CapturingServerCertVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, RustlsError> {
        let digest = sha256_bytes(end_entity.as_ref());
        *self
            .fingerprint
            .lock()
            .expect("certificate capture lock poisoned") = Some(bytes_to_hex(&digest));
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
    use serde_json::json;

    const SAMPLE_HEX: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn normalize_and_format_fingerprints() {
        assert_eq!(
            TlsPolicy::normalize_fingerprint(SAMPLE_HEX).unwrap(),
            SAMPLE_HEX
        );
        assert_eq!(
            TlsPolicy::normalize_fingerprint(&format!(
                "sha256:{}",
                SAMPLE_HEX.to_ascii_uppercase()
            ))
            .unwrap(),
            SAMPLE_HEX
        );
        let colon = TlsPolicy::format_fingerprint(SAMPLE_HEX);
        assert!(colon.starts_with("01:23:45:67:89:AB:CD:EF:"));
        assert_eq!(colon.len(), 64 + 31);
        assert_eq!(
            TlsPolicy::normalize_fingerprint(&colon).unwrap(),
            SAMPLE_HEX
        );

        assert!(TlsPolicy::normalize_fingerprint("deadbeef").is_err());
        assert!(
            TlsPolicy::normalize_fingerprint(
                "zz23456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
            )
            .is_err()
        );
    }

    #[test]
    fn from_config_modes_and_legacy_fallback() {
        assert_eq!(
            TlsPolicy::from_config(&json!({})).unwrap(),
            TlsPolicy::Verify
        );
        assert_eq!(
            TlsPolicy::from_config(&json!({ "insecure_tls": true })).unwrap(),
            TlsPolicy::Insecure
        );
        assert_eq!(
            TlsPolicy::from_config(&json!({ "tls_mode": "verify", "insecure_tls": true })).unwrap(),
            TlsPolicy::Verify
        );
        assert_eq!(
            TlsPolicy::from_config(&json!({ "tls_mode": "insecure" })).unwrap(),
            TlsPolicy::Insecure
        );
        assert_eq!(
            TlsPolicy::from_config(&json!({
                "tls_mode": "pin",
                "cert_fingerprint": format!("SHA256:{}", TlsPolicy::format_fingerprint(SAMPLE_HEX))
            }))
            .unwrap(),
            TlsPolicy::PinFingerprint(SAMPLE_HEX.to_owned())
        );
        assert_eq!(
            TlsPolicy::from_config(&json!({
                "ca_cert_path": "/etc/ssl/pve-ca.pem"
            }))
            .unwrap(),
            TlsPolicy::CustomCa(PathBuf::from("/etc/ssl/pve-ca.pem"))
        );
        assert!(TlsPolicy::from_config(&json!({ "tls_mode": "custom_ca" })).is_err());
        assert!(TlsPolicy::from_config(&json!({ "tls_mode": "pin" })).is_err());
        assert!(TlsPolicy::from_config(&json!({ "tls_mode": "unknown" })).is_err());
    }

    #[test]
    fn parse_pem_certificates_handles_multiple_and_errors() {
        let cert_a = BASE64_STANDARD.encode(b"der-bytes-a");
        let cert_b = BASE64_STANDARD.encode(b"der-bytes-b");
        let pem = format!(
            "noise\n{PEM_CERT_BEGIN}\n{cert_a}\n{PEM_CERT_END}\n\
             {PEM_CERT_BEGIN}\n{cert_b}\n{PEM_CERT_END}\n"
        );
        let parsed = parse_pem_certificates(&pem).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].as_ref(), b"der-bytes-a");
        assert_eq!(parsed[1].as_ref(), b"der-bytes-b");

        assert!(parse_pem_certificates("not a cert").is_err());
        assert!(parse_pem_certificates(PEM_CERT_BEGIN).is_err());
    }

    #[test]
    fn pinned_verifier_accepts_match_and_rejects_mismatch() {
        let verifier = PinnedFingerprintVerifier {
            expected_sha256: sha256_bytes(b"leaf-cert-der"),
        };
        let server = ServerName::try_from("pve.local".to_owned()).unwrap();

        let good = CertificateDer::from(b"leaf-cert-der".to_vec());
        assert!(
            verifier
                .verify_server_cert(&good, &[], &server, &[], UnixTime::now())
                .is_ok()
        );

        let bad = CertificateDer::from(b"other-cert-der".to_vec());
        assert!(
            verifier
                .verify_server_cert(&bad, &[], &server, &[], UnixTime::now())
                .is_err()
        );
    }

    #[test]
    fn build_clients_for_pin_and_insecure() {
        let pin = TlsPolicy::PinFingerprint(SAMPLE_HEX.to_owned());
        assert!(build_rustls_client_config(&pin).is_ok());
        assert!(build_http_client(&pin, Duration::from_secs(5)).is_ok());

        assert!(build_rustls_client_config(&TlsPolicy::Insecure).is_ok());
        assert!(build_http_client(&TlsPolicy::Insecure, Duration::from_secs(5)).is_ok());
        assert!(build_http_client(&TlsPolicy::Verify, Duration::from_secs(5)).is_ok());
    }

    #[test]
    fn parse_host_and_port_variants() {
        assert_eq!(
            parse_host_and_port("https://pve.local:8006/api2/json").unwrap(),
            ("pve.local".to_owned(), 8006)
        );
        assert_eq!(
            parse_host_and_port("pve.local").unwrap(),
            ("pve.local".to_owned(), 443)
        );
        assert_eq!(
            parse_host_and_port("https://[::1]:8443/").unwrap(),
            ("::1".to_owned(), 8443)
        );
    }
}
