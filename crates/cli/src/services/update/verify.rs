//! SHA-256 checksum and Sigstore Cosign signature verification.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::Path;
use std::process::{Command, Stdio};

pub const COSIGN_IDENTITY_REGEXP: &str = r"^https://github\.com/abdoufermat5/bayesian-ssh/\.github/workflows/release\.yml@refs/(tags/v.+|heads/main)$";
pub const COSIGN_OIDC_ISSUER: &str = "https://token.actions.githubusercontent.com";

const READ_CHUNK_SIZE: usize = 64 * 1024;

/// Outcome of verifying `SHA256SUMS.sigstore.json` with `cosign`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CosignStatus {
    Verified,
    SkippedNoCosign,
    Failed(String),
}

/// Combined integrity verification report for a downloaded release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationReport {
    pub sha256_verified: bool,
    pub cosign_status: CosignStatus,
}

/// Parse a GNU `sha256sum` manifest, supporting both text (`  `) and binary (` *`)
/// separators and stripping any leading `./` from filenames.
pub fn parse_sha256sums(content: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((hex, rest)) = trimmed.split_once(|c: char| c.is_ascii_whitespace()) else {
            continue;
        };
        if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let name = rest.trim().strip_prefix('*').unwrap_or_else(|| rest.trim());
        let clean_name = name.strip_prefix("./").unwrap_or(name);
        if !clean_name.is_empty() {
            map.insert(clean_name.to_string(), hex.to_ascii_lowercase());
        }
    }
    map
}

/// Compute the lowercase hex SHA-256 digest of a file using 64 KiB streaming reads.
pub fn sha256_file_hex(path: &Path) -> Result<String> {
    let mut file = File::open(path)
        .with_context(|| format!("failed to open '{}' for hashing", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; READ_CHUNK_SIZE];
    loop {
        let n = file
            .read(&mut buf)
            .with_context(|| format!("failed to read '{}' for hashing", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    Ok(bytes_to_hex(&digest))
}

/// Verify `path` matches the expected SHA-256 digest for `asset_name` in `sums`.
/// Comparison is performed in constant time over decoded 32-byte digests.
pub fn verify_file_checksum(
    path: &Path,
    asset_name: &str,
    sums: &HashMap<String, String>,
) -> Result<()> {
    let expected_hex = sums
        .get(asset_name)
        .with_context(|| format!("SHA256SUMS has no entry for '{asset_name}'"))?;
    let expected = decode_hex_32(expected_hex)
        .with_context(|| format!("invalid SHA-256 digest for '{asset_name}'"))?;
    let actual_hex = sha256_file_hex(path)?;
    let actual = decode_hex_32(&actual_hex)?;

    if !constant_time_eq(&expected, &actual) {
        bail!("SHA-256 mismatch for '{asset_name}': expected {expected_hex}, got {actual_hex}");
    }
    Ok(())
}

/// Return `true` when `cosign` is installed and executable on `PATH`.
pub fn is_cosign_available() -> bool {
    Command::new("cosign")
        .arg("version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Verify `sums_path` against `bundle_path` using the release workflow's GitHub OIDC identity.
pub fn verify_cosign_bundle(
    sums_path: &Path,
    bundle_path: &Path,
    require_signature: bool,
) -> Result<CosignStatus> {
    let output = match Command::new("cosign")
        .arg("verify-blob")
        .arg("--bundle")
        .arg(bundle_path)
        .arg("--certificate-identity-regexp")
        .arg(COSIGN_IDENTITY_REGEXP)
        .arg("--certificate-oidc-issuer")
        .arg(COSIGN_OIDC_ISSUER)
        .arg(sums_path)
        .output()
    {
        Ok(out) => out,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            if require_signature {
                bail!(
                    "cosign is required to verify the release signature but was not found on PATH"
                );
            }
            return Ok(CosignStatus::SkippedNoCosign);
        }
        Err(err) => {
            return Err(err).context("failed to execute cosign");
        }
    };

    if output.status.success() {
        return Ok(CosignStatus::Verified);
    }

    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let msg = if stderr.is_empty() {
        format!("cosign exited with status {}", output.status)
    } else {
        stderr
    };
    bail!("cosign signature verification failed: {msg}");
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn decode_hex_32(hex: &str) -> Result<[u8; 32]> {
    let bytes = hex.as_bytes();
    if bytes.len() != 64 {
        bail!("expected 64 hex characters, got {}", bytes.len());
    }
    let mut out = [0u8; 32];
    for (i, slot) in out.iter_mut().enumerate() {
        let hi = hex_nibble(bytes[i * 2])?;
        let lo = hex_nibble(bytes[i * 2 + 1])?;
        *slot = (hi << 4) | lo;
    }
    Ok(out)
}

fn hex_nibble(b: u8) -> Result<u8> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => bail!("invalid hex character '{}'", b as char),
    }
}

fn constant_time_eq(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn parses_text_and_binary_sha256sums_lines() {
        let h1 = "a".repeat(64);
        let h2 = "B".repeat(64);
        let content = format!(
            "# comment\n\n{h1}  bayesian-ssh-linux-x86_64\n{h2} *./bayesian-ssh_3.0.0_amd64.deb\nbad line\n"
        );
        let map = parse_sha256sums(&content);
        assert_eq!(map.get("bayesian-ssh-linux-x86_64"), Some(&h1));
        assert_eq!(
            map.get("bayesian-ssh_3.0.0_amd64.deb"),
            Some(&"b".repeat(64))
        );
        assert_eq!(map.len(), 2);
    }

    #[test]
    fn verifies_matching_and_rejects_mismatched_checksums() {
        let mut tmp = tempfile::NamedTempFile::new().unwrap();
        tmp.write_all(b"bayesian-ssh update payload").unwrap();
        tmp.flush().unwrap();

        let digest = sha256_file_hex(tmp.path()).unwrap();
        let mut sums = HashMap::new();
        sums.insert("asset.bin".to_string(), digest);
        verify_file_checksum(tmp.path(), "asset.bin", &sums).unwrap();

        assert!(verify_file_checksum(tmp.path(), "missing.bin", &sums).is_err());

        sums.insert("asset.bin".to_string(), "0".repeat(64));
        assert!(verify_file_checksum(tmp.path(), "asset.bin", &sums).is_err());
    }

    #[test]
    fn constant_time_compare_detects_differences() {
        let a = [0x42u8; 32];
        let mut b = a;
        assert!(constant_time_eq(&a, &b));
        b[31] ^= 1;
        assert!(!constant_time_eq(&a, &b));
    }
}
