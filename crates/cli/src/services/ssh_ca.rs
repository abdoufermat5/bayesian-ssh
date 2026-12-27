//! OIDC PKCE flow and ephemeral OpenSSH CA certificate issuance.
//!
//! Supports:
//! - HashiCorp Vault SSH secrets engine (`POST /v1/{mount}/sign/{role}`)
//! - Smallstep CA (`POST /1.0/sign`)
//! - bssh Teams CA (`POST /v1/ca/sign`)

use anyhow::{Context, Result, bail, ensure};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Utc};
use rand::RngCore;
use rand::rngs::OsRng;
use reqwest::header::{AUTHORIZATION, CONTENT_TYPE};
use russh::keys::ssh_key::{Certificate, HashAlg};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fmt;
use std::time::Duration;
use zeroize::Zeroizing;

const HTTP_TIMEOUT: Duration = Duration::from_secs(30);
const HTTP_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Supported ephemeral SSH certificate authority backends.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CaBackend {
    /// HashiCorp Vault SSH secrets engine (`POST /v1/{mount}/sign/{role}`).
    Vault { mount: String, role: String },
    /// Smallstep CA (`POST /1.0/sign`).
    Smallstep {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provisioner: Option<String>,
    },
    /// bssh Teams managed SSH CA (`POST /v1/ca/sign`).
    BsshTeams,
}

/// Configuration for OIDC PKCE authentication and ephemeral SSH certificate signing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OidcCaConfig {
    pub issuer_url: String,
    pub authorize_endpoint: String,
    pub token_endpoint: String,
    pub client_id: String,
    pub redirect_uri: String,
    pub scopes: Vec<String>,
    pub ca_url: String,
    pub backend: CaBackend,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_seconds: Option<u64>,
    #[serde(default)]
    pub principals: Vec<String>,
}

/// RFC 7636 PKCE verifier/challenge pair using the `S256` method.
pub struct PkceChallenge {
    /// Secret code verifier (zeroized on drop).
    pub verifier: Zeroizing<String>,
    /// Base64url-encoded SHA-256 digest of `verifier`.
    pub challenge: String,
    /// Challenge method (`"S256"`).
    pub method: &'static str,
}

impl fmt::Debug for PkceChallenge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PkceChallenge")
            .field("verifier", &"<redacted>")
            .field("challenge", &self.challenge)
            .field("method", &self.method)
            .finish()
    }
}

/// OAuth/OIDC token exchange response with zeroizing token storage.
pub struct OidcTokenResponse {
    pub access_token: Zeroizing<String>,
    pub id_token: Option<Zeroizing<String>>,
    pub expires_in: Option<u64>,
}

impl fmt::Debug for OidcTokenResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OidcTokenResponse")
            .field("access_token", &"<redacted>")
            .field("id_token", &self.id_token.as_ref().map(|_| "<redacted>"))
            .field("expires_in", &self.expires_in)
            .finish()
    }
}

/// Issued ephemeral OpenSSH user certificate and parsed validity metadata.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EphemeralCert {
    pub cert_openssh: String,
    pub principals: Vec<String>,
    pub valid_after: DateTime<Utc>,
    pub valid_before: DateTime<Utc>,
    pub ca_fingerprint: Option<String>,
}

impl EphemeralCert {
    /// Returns `true` when `now + margin >= valid_before`, signaling that the
    /// certificate should be renewed proactively.
    pub fn needs_renewal(&self, now: DateTime<Utc>, margin: Duration) -> bool {
        let Ok(chrono_margin) = chrono::Duration::from_std(margin) else {
            return true;
        };
        match now.checked_add_signed(chrono_margin) {
            Some(deadline) => deadline >= self.valid_before,
            None => true,
        }
    }
}

/// Generate a cryptographically random RFC 7636 `S256` PKCE verifier and challenge.
pub fn generate_pkce() -> PkceChallenge {
    let mut raw = Zeroizing::new([0u8; 32]);
    OsRng.fill_bytes(&mut raw[..]);
    let verifier = Zeroizing::new(URL_SAFE_NO_PAD.encode(&raw[..]));
    let challenge = compute_s256_challenge(&verifier);
    PkceChallenge {
        verifier,
        challenge,
        method: "S256",
    }
}

fn compute_s256_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// RFC 3986 percent-encoding for query parameters and `application/x-www-form-urlencoded` bodies.
fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(hex_upper(byte >> 4));
            out.push(hex_upper(byte & 0x0f));
        }
    }
    out
}

fn hex_upper(nibble: u8) -> char {
    match nibble {
        0..=9 => (b'0' + nibble) as char,
        10..=15 => (b'A' + (nibble - 10)) as char,
        _ => '0',
    }
}

fn encode_form(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", percent_encode(k), percent_encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// Build the OIDC authorization URL containing the PKCE `S256` challenge and CSRF `state`.
pub fn build_authorize_url(config: &OidcCaConfig, pkce: &PkceChallenge, state: &str) -> String {
    let scope = config.scopes.join(" ");
    let query = encode_form(&[
        ("response_type", "code"),
        ("client_id", &config.client_id),
        ("redirect_uri", &config.redirect_uri),
        ("scope", &scope),
        ("state", state),
        ("code_challenge", &pkce.challenge),
        ("code_challenge_method", pkce.method),
    ]);
    let sep = if config.authorize_endpoint.contains('?') {
        '&'
    } else {
        '?'
    };
    format!("{}{sep}{query}", config.authorize_endpoint)
}

fn build_http_client() -> Result<reqwest::Client> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder()
        .timeout(HTTP_TIMEOUT)
        .connect_timeout(HTTP_CONNECT_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(format!("bayesian-ssh/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .context("failed to build HTTP client for OIDC/SSH CA")
}

fn validate_endpoint_url(raw: &str) -> Result<String> {
    let parsed =
        reqwest::Url::parse(raw.trim()).with_context(|| format!("invalid endpoint URL: {raw}"))?;
    let host = parsed.host_str().unwrap_or_default();
    let is_loopback = matches!(host, "localhost" | "127.0.0.1" | "::1" | "[::1]");
    ensure!(
        parsed.scheme() == "https" || (parsed.scheme() == "http" && is_loopback),
        "refusing insecure non-HTTPS endpoint URL '{raw}' (only HTTPS or loopback HTTP allowed)"
    );
    Ok(raw.trim().trim_end_matches('/').to_string())
}

/// Exchange an OIDC authorization code and PKCE verifier for tokens.
pub async fn exchange_oidc_code(
    config: &OidcCaConfig,
    code: &str,
    verifier: &str,
) -> Result<OidcTokenResponse> {
    let token_url = validate_endpoint_url(&config.token_endpoint)?;
    let client = build_http_client()?;
    let body = encode_form(&[
        ("grant_type", "authorization_code"),
        ("client_id", &config.client_id),
        ("redirect_uri", &config.redirect_uri),
        ("code", code),
        ("code_verifier", verifier),
    ]);

    let resp = client
        .post(&token_url)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
        .context("OIDC token exchange request failed")?;

    let status = resp.status();
    let payload: Value = resp
        .json()
        .await
        .context("failed to decode OIDC token response JSON")?;
    ensure!(
        status.is_success(),
        "OIDC token endpoint returned HTTP {status}: {payload}"
    );

    let access_token = payload
        .get("access_token")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("OIDC token response missing 'access_token'"))?;
    let id_token = payload
        .get("id_token")
        .and_then(Value::as_str)
        .map(|s| Zeroizing::new(s.to_string()));
    let expires_in = payload.get("expires_in").and_then(Value::as_u64);

    Ok(OidcTokenResponse {
        access_token: Zeroizing::new(access_token.to_string()),
        id_token,
        expires_in,
    })
}

fn parse_openssh_cert_metadata(
    cert_openssh: &str,
    requested_principals: &[String],
    ttl_seconds: Option<u64>,
) -> EphemeralCert {
    let trimmed = cert_openssh.trim().to_string();
    if let Ok(parsed) = Certificate::from_openssh(&trimmed) {
        let valid_after =
            DateTime::from_timestamp(i64::try_from(parsed.valid_after()).unwrap_or(0), 0)
                .unwrap_or_else(Utc::now);
        let valid_before =
            DateTime::from_timestamp(i64::try_from(parsed.valid_before()).unwrap_or(i64::MAX), 0)
                .unwrap_or_else(Utc::now);
        let ca_fingerprint = Some(
            parsed
                .signature_key()
                .fingerprint(HashAlg::Sha256)
                .to_string(),
        );
        return EphemeralCert {
            cert_openssh: trimmed,
            principals: parsed.valid_principals().to_vec(),
            valid_after,
            valid_before,
            ca_fingerprint,
        };
    }

    let now = Utc::now();
    let ttl = ttl_seconds
        .and_then(|s| i64::try_from(s).ok())
        .and_then(chrono::Duration::try_seconds)
        .unwrap_or_else(|| chrono::Duration::hours(1));
    EphemeralCert {
        cert_openssh: trimmed,
        principals: requested_principals.to_vec(),
        valid_after: now,
        valid_before: now + ttl,
        ca_fingerprint: None,
    }
}

/// Request a signed ephemeral OpenSSH user certificate from the configured CA backend.
pub async fn request_ephemeral_cert(
    config: &OidcCaConfig,
    auth_token: &str,
    public_key_openssh: &str,
    principals: &[String],
) -> Result<EphemeralCert> {
    let base_url = validate_endpoint_url(&config.ca_url)?;
    let client = build_http_client()?;
    let effective_principals = if principals.is_empty() {
        config.principals.as_slice()
    } else {
        principals
    };

    let resp = match &config.backend {
        CaBackend::Vault { mount, role } => {
            let mount_clean = mount.trim_matches('/');
            let url = format!("{base_url}/v1/{mount_clean}/sign/{role}");
            let mut body = json!({
                "public_key": public_key_openssh.trim(),
                "valid_principals": effective_principals.join(","),
            });
            if let Some(ttl) = config.ttl_seconds {
                body["ttl"] = json!(format!("{ttl}s"));
            }
            client
                .post(&url)
                .header("X-Vault-Token", auth_token)
                .json(&body)
                .send()
                .await
                .context("Vault SSH sign request failed")?
        }
        CaBackend::Smallstep { provisioner } => {
            let url = format!("{base_url}/1.0/sign");
            let mut body = json!({
                "publicKey": public_key_openssh.trim(),
                "principals": effective_principals,
                "ott": auth_token,
            });
            if let Some(prov) = provisioner {
                body["provisioner"] = json!(prov);
            }
            if let Some(ttl) = config.ttl_seconds
                && let Some(dur) = chrono::Duration::try_seconds(i64::try_from(ttl).unwrap_or(3600))
            {
                body["notAfter"] = json!((Utc::now() + dur).to_rfc3339());
            }
            client
                .post(&url)
                .header(AUTHORIZATION, format!("Bearer {auth_token}"))
                .json(&body)
                .send()
                .await
                .context("Smallstep CA sign request failed")?
        }
        CaBackend::BsshTeams => {
            let url = format!("{base_url}/v1/ca/sign");
            let mut body = json!({
                "public_key": public_key_openssh.trim(),
                "principals": effective_principals,
            });
            if let Some(ttl) = config.ttl_seconds {
                body["ttl_seconds"] = json!(ttl);
            }
            client
                .post(&url)
                .header(AUTHORIZATION, format!("Bearer {auth_token}"))
                .json(&body)
                .send()
                .await
                .context("bssh Teams CA sign request failed")?
        }
    };

    let status = resp.status();
    let payload: Value = resp
        .json()
        .await
        .context("failed to decode SSH CA response JSON")?;
    ensure!(
        status.is_success(),
        "SSH CA signing endpoint returned HTTP {status}: {payload}"
    );

    let cert_str = match &config.backend {
        CaBackend::Vault { .. } => payload.pointer("/data/signed_key").and_then(Value::as_str),
        CaBackend::Smallstep { .. } => payload.get("crt").and_then(Value::as_str),
        CaBackend::BsshTeams => payload
            .get("cert_openssh")
            .or_else(|| payload.get("certificate"))
            .or_else(|| payload.get("signed_key"))
            .and_then(Value::as_str),
    };

    let Some(cert_openssh) = cert_str else {
        bail!("SSH CA response did not contain a signed certificate: {payload}");
    };

    Ok(parse_openssh_cert_metadata(
        cert_openssh,
        effective_principals,
        config.ttl_seconds,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn sample_config() -> OidcCaConfig {
        OidcCaConfig {
            issuer_url: "https://idp.example.com".to_string(),
            authorize_endpoint: "https://idp.example.com/authorize".to_string(),
            token_endpoint: "https://idp.example.com/token".to_string(),
            client_id: "bssh-cli".to_string(),
            redirect_uri: "http://127.0.0.1:8765/callback".to_string(),
            scopes: vec![
                "openid".to_string(),
                "profile".to_string(),
                "email".to_string(),
            ],
            ca_url: "https://ca.example.com".to_string(),
            backend: CaBackend::Vault {
                mount: "ssh-client-signer".to_string(),
                role: "developer".to_string(),
            },
            ttl_seconds: Some(3600),
            principals: vec!["alice".to_string()],
        }
    }

    #[test]
    fn pkce_s256_matches_rfc7636_vector() {
        // RFC 7636 Appendix B test vector.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let expected = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert_eq!(compute_s256_challenge(verifier), expected);

        let generated = generate_pkce();
        assert_eq!(generated.method, "S256");
        assert_eq!(generated.verifier.len(), 43);
        assert_eq!(
            generated.challenge,
            compute_s256_challenge(&generated.verifier)
        );
    }

    #[test]
    fn build_authorize_url_encodes_all_query_parameters() {
        let cfg = sample_config();
        let pkce = generate_pkce();
        let url = build_authorize_url(&cfg, &pkce, "st+ate=1&2");
        assert!(url.starts_with("https://idp.example.com/authorize?"));
        assert!(url.contains("response_type=code"));
        assert!(url.contains("client_id=bssh-cli"));
        assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A8765%2Fcallback"));
        assert!(url.contains("scope=openid%20profile%20email"));
        assert!(url.contains("state=st%2Bate%3D1%262"));
        assert!(url.contains(&format!("code_challenge={}", pkce.challenge)));
        assert!(url.contains("code_challenge_method=S256"));
    }

    #[test]
    fn cert_needs_renewal_respects_margin() {
        let valid_after = Utc.timestamp_opt(1_700_000_000, 0).unwrap();
        let valid_before = Utc.timestamp_opt(1_700_003_600, 0).unwrap();
        let cert = EphemeralCert {
            cert_openssh: "ssh-ed25519-cert-v01@openssh.com AAA...".to_string(),
            principals: vec!["alice".to_string()],
            valid_after,
            valid_before,
            ca_fingerprint: Some("SHA256:abc".to_string()),
        };

        let plenty_of_time = Utc.timestamp_opt(1_700_000_600, 0).unwrap();
        assert!(!cert.needs_renewal(plenty_of_time, Duration::from_secs(300)));

        let exact_boundary = Utc.timestamp_opt(1_700_003_300, 0).unwrap();
        assert!(cert.needs_renewal(exact_boundary, Duration::from_secs(300)));

        let expired = Utc.timestamp_opt(1_700_004_000, 0).unwrap();
        assert!(cert.needs_renewal(expired, Duration::from_secs(0)));
    }

    #[test]
    fn validate_endpoint_url_rejects_remote_http() {
        assert!(validate_endpoint_url("https://vault.example.com").is_ok());
        assert!(validate_endpoint_url("http://127.0.0.1:8200").is_ok());
        assert!(validate_endpoint_url("http://localhost:9000").is_ok());
        assert!(validate_endpoint_url("http://vault.example.com").is_err());
    }
}
