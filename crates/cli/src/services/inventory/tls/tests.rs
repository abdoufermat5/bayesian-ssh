use super::client::{parse_host_and_port, parse_pem_certificates, sha256_bytes};
use super::verifier::PinnedFingerprintVerifier;
use super::*;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use rustls::client::danger::ServerCertVerifier;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use serde_json::json;
use std::time::Duration;

const SAMPLE_HEX: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

#[test]
fn normalize_and_format_fingerprints() {
    assert_eq!(
        TlsPolicy::normalize_fingerprint(SAMPLE_HEX).unwrap(),
        SAMPLE_HEX
    );
    assert_eq!(
        TlsPolicy::normalize_fingerprint(&format!("sha256:{}", SAMPLE_HEX.to_ascii_uppercase()))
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
