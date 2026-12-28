//! Unified TLS policy for REST (`reqwest`) and WebSocket (`rustls`) clients.
//!
//! Supports four explicit verification modes:
//! - [`TlsPolicy::Verify`]: standard system root certificate verification.
//! - [`TlsPolicy::CustomCa`]: trust a user-supplied PEM CA certificate bundle.
//! - [`TlsPolicy::PinFingerprint`]: pin the peer leaf certificate's SHA-256
//!   digest while still verifying the TLS handshake signature.
//! - [`TlsPolicy::Insecure`]: accept any server certificate (explicit opt-in).

mod client;
mod verifier;

pub use self::client::{
    build_http_client, build_rustls_client_config, probe_server_cert_fingerprint,
};

use std::path::PathBuf;

use anyhow::{Result, anyhow, bail};

use super::{config_bool, config_str, expand_tilde};

const PEM_CERT_BEGIN: &str = "-----BEGIN CERTIFICATE-----";
const PEM_CERT_END: &str = "-----END CERTIFICATE-----";
const HEX_LOWER: &[u8; 16] = b"0123456789abcdef";

const SYSTEM_CA_BUNDLE_PATHS: &[&str] = &[
    "/etc/ssl/certs/ca-certificates.crt",
    "/etc/pki/tls/certs/ca-bundle.crt",
    "/etc/ssl/ca-bundle.pem",
    "/etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem",
    "/etc/ssl/cert.pem",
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

#[cfg(test)]
mod tests;
