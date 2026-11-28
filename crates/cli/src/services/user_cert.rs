//! Inspection and expiry checking for ephemeral OpenSSH user certificates
//! (`<key>-cert.pub`), mirroring Kerberos ticket freshness checks.

use russh::keys::ssh_key::Certificate;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Parsed status of a companion OpenSSH user certificate (`<key>-cert.pub`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserCertStatus {
    pub cert_path: PathBuf,
    pub key_id: String,
    pub principals: Vec<String>,
    pub valid_after: u64,
    pub valid_before: u64,
    pub valid: bool,
    pub expired: bool,
    /// Positive when valid; negative when expired.
    pub seconds_remaining: i64,
}

impl UserCertStatus {
    /// Human-readable one-line status for `bssh key` and pre-connect notices.
    pub fn format_summary(&self) -> String {
        let principals = if self.principals.is_empty() {
            "any".to_string()
        } else {
            self.principals.join(",")
        };
        if self.valid {
            format!(
                "cert valid ({} left, principals: {principals})",
                format_ttl(self.seconds_remaining.unsigned_abs())
            )
        } else if self.expired {
            format!(
                "cert EXPIRED ({} ago, principals: {principals})",
                format_ttl(self.seconds_remaining.unsigned_abs())
            )
        } else {
            format!("cert not yet valid (principals: {principals})")
        }
    }
}

/// Companion certificate path OpenSSH looks for next to a private/public key.
pub fn companion_cert_path(key_path: &Path) -> PathBuf {
    let raw = key_path.to_string_lossy();
    let stem = raw.strip_suffix(".pub").unwrap_or(&raw);
    if stem.ends_with("-cert") {
        PathBuf::from(format!("{stem}.pub"))
    } else {
        PathBuf::from(format!("{stem}-cert.pub"))
    }
}

/// Inspect `<key_path>-cert.pub` if present and parseable as an OpenSSH certificate.
pub fn inspect_user_cert(key_path: &Path) -> Option<UserCertStatus> {
    let cert_path = companion_cert_path(key_path);
    let content = std::fs::read_to_string(&cert_path).ok()?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    parse_cert_at(&content, cert_path, now)
}

pub(crate) fn parse_cert_at(
    openssh_cert: &str,
    cert_path: PathBuf,
    now_secs: u64,
) -> Option<UserCertStatus> {
    let cert = Certificate::from_openssh(openssh_cert.trim()).ok()?;
    let valid_after = cert.valid_after();
    let valid_before = cert.valid_before();
    let expired = now_secs >= valid_before;
    let valid = now_secs >= valid_after && !expired;
    let seconds_remaining = (valid_before as i128 - now_secs as i128)
        .clamp(i64::MIN as i128, i64::MAX as i128) as i64;
    Some(UserCertStatus {
        cert_path,
        key_id: cert.key_id().to_string(),
        principals: cert.valid_principals().to_vec(),
        valid_after,
        valid_before,
        valid,
        expired,
        seconds_remaining,
    })
}

fn format_ttl(secs: u64) -> String {
    if secs >= 3600 {
        let h = secs / 3600;
        let m = (secs % 3600) / 60;
        format!("{h}h {m}m")
    } else if secs >= 60 {
        format!("{}m", secs / 60)
    } else {
        format!("{secs}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh::keys::ssh_key::certificate::{Builder, CertType};
    use russh::keys::ssh_key::private::Ed25519Keypair;
    use russh::keys::ssh_key::PrivateKey;

    fn mint_test_cert(valid_after: u64, valid_before: u64) -> String {
        let ca_kp = Ed25519Keypair::from_seed(&[7u8; 32]);
        let ca = PrivateKey::from(ca_kp);
        let user_kp = Ed25519Keypair::from_seed(&[9u8; 32]);
        let user_pub = PrivateKey::from(user_kp).public_key().clone();
        let mut builder = Builder::new(
            vec![1u8; 32],
            user_pub.key_data().clone(),
            valid_after,
            valid_before,
        )
        .unwrap();
        builder.serial(1).unwrap();
        builder.key_id("alice@example.com").unwrap();
        builder.cert_type(CertType::User).unwrap();
        builder.valid_principal("deploy").unwrap();
        builder.sign(&ca).unwrap().to_openssh().unwrap()
    }

    #[test]
    fn inspect_valid_and_expired_user_certs() {
        let cert_str = mint_test_cert(1_000, 5_000);
        let valid = parse_cert_at(&cert_str, PathBuf::from("id_ed25519-cert.pub"), 2_000).unwrap();
        assert!(valid.valid);
        assert!(!valid.expired);
        assert_eq!(valid.seconds_remaining, 3_000);
        assert_eq!(valid.principals, vec!["deploy"]);
        assert!(valid.format_summary().contains("cert valid"));

        let expired =
            parse_cert_at(&cert_str, PathBuf::from("id_ed25519-cert.pub"), 6_000).unwrap();
        assert!(!expired.valid);
        assert!(expired.expired);
        assert_eq!(expired.seconds_remaining, -1_000);
        assert!(expired.format_summary().contains("cert EXPIRED"));
    }
}
