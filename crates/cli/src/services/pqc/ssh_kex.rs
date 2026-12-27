//! OpenSSH post-quantum key exchange policy, classification, and `SSH_MSG_KEXINIT` parser.

use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// OpenSSH KEX preference list offering hybrid PQ algorithms first with
/// classical Curve25519 fallbacks for compatibility.
pub const PREFERRED_OPENSSH_KEX: &str = "mlkem768x25519-sha256,sntrup761x25519-sha512@openssh.com,sntrup761x25519-sha512,mlkem768nistp256-sha256,curve25519-sha256,curve25519-sha256@libssh.org";

/// Strict PQ-only KEX list used when [`PqcPolicy::Require`] is active so
/// classical-only servers fail closed during KEX negotiation.
pub const REQUIRE_PQ_OPENSSH_KEX: &str = "mlkem768x25519-sha256,sntrup761x25519-sha512@openssh.com,sntrup761x25519-sha512,mlkem768nistp256-sha256,mlkem1024nistp384-sha384";

/// Recognized hybrid post-quantum SSH KEX algorithms.
const PQ_KEX_ALGORITHMS: &[&str] = &[
    "mlkem768x25519-sha256",
    "mlkem768nistp256-sha256",
    "mlkem1024nistp384-sha384",
    "sntrup761x25519-sha512",
    "sntrup761x25519-sha512@openssh.com",
];

/// SSH2 `SSH_MSG_KEXINIT` message type (RFC 4253 §7.1).
pub const SSH_MSG_KEXINIT: u8 = 20;

/// Safety cap for a single SSH2 name-list field in `SSH_MSG_KEXINIT`.
const MAX_KEXINIT_NAMELIST_LEN: usize = 65_536;

/// Policy governing post-quantum KEX negotiation on SSH connections.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PqcPolicy {
    /// Prefer PQ hybrid KEX algorithms, falling back silently to classical.
    #[default]
    Prefer,
    /// Require a PQ hybrid KEX algorithm; fail closed on classical-only peers.
    Require,
    /// Prefer PQ hybrid KEX algorithms and emit a warning on classical fallback.
    WarnClassical,
}

impl fmt::Display for PqcPolicy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Prefer => f.write_str("prefer"),
            Self::Require => f.write_str("require"),
            Self::WarnClassical => f.write_str("warn-classical"),
        }
    }
}

impl FromStr for PqcPolicy {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "prefer" => Ok(Self::Prefer),
            "require" => Ok(Self::Require),
            "warn-classical" | "warn_classical" | "warn" => Ok(Self::WarnClassical),
            other => {
                bail!("unknown PQC policy '{other}' (expected prefer, require, warn-classical)")
            }
        }
    }
}

/// Classification of an SSH KEX algorithm.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "tier", rename_all = "snake_case")]
pub enum KexClassification {
    PostQuantum { algorithm: String },
    Classical { algorithm: String },
    Unknown,
}

impl KexClassification {
    /// Returns `true` if the algorithm is a recognized hybrid PQ KEX.
    pub fn is_post_quantum(&self) -> bool {
        matches!(self, Self::PostQuantum { .. })
    }
}

/// Classify an SSH KEX algorithm name as post-quantum, classical, or unknown.
pub fn classify_kex(kex_name: &str) -> KexClassification {
    let normalized = kex_name.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return KexClassification::Unknown;
    }
    if PQ_KEX_ALGORITHMS.contains(&normalized.as_str()) {
        KexClassification::PostQuantum {
            algorithm: normalized,
        }
    } else {
        KexClassification::Classical {
            algorithm: normalized,
        }
    }
}

/// Build OpenSSH CLI options enforcing the requested [`PqcPolicy`].
///
/// Under [`PqcPolicy::Require`], only hybrid PQ KEX algorithms are offered so
/// negotiation fails closed against classical-only servers.
pub fn openssh_kex_args(policy: PqcPolicy) -> Vec<String> {
    let list = match policy {
        PqcPolicy::Require => REQUIRE_PQ_OPENSSH_KEX,
        PqcPolicy::Prefer | PqcPolicy::WarnClassical => PREFERRED_OPENSSH_KEX,
    };
    vec!["-o".to_string(), format!("KexAlgorithms={list}")]
}

/// Enforce `policy` against the negotiated (or best advertised) KEX classification.
///
/// - Returns `Err` when `policy == Require` and the KEX is not post-quantum.
/// - Returns `Ok(Some(warning))` when `policy == WarnClassical` and the KEX is not post-quantum.
/// - Returns `Ok(None)` otherwise.
pub fn enforce_policy(policy: PqcPolicy, negotiated: &KexClassification) -> Result<Option<String>> {
    if negotiated.is_post_quantum() {
        return Ok(None);
    }

    match (policy, negotiated) {
        (PqcPolicy::Require, KexClassification::Classical { algorithm }) => {
            bail!(
                "PQC policy 'require' rejected classical KEX '{algorithm}' \
                 (upgrade remote OpenSSH to 9.0+ / 9.9+ for hybrid ML-KEM/sntrup761 support)"
            )
        }
        (PqcPolicy::Require, KexClassification::Unknown) => {
            bail!("PQC policy 'require' rejected unknown/missing KEX algorithm")
        }
        (PqcPolicy::WarnClassical, KexClassification::Classical { algorithm }) => {
            Ok(Some(format!(
                "WARNING: negotiated classical KEX '{algorithm}'; session is not protected against harvest-now-decrypt-later attacks"
            )))
        }
        (PqcPolicy::WarnClassical, KexClassification::Unknown) => Ok(Some(
            "WARNING: unable to verify negotiated KEX algorithm is post-quantum".to_string(),
        )),
        (PqcPolicy::Prefer, _) | (_, KexClassification::PostQuantum { .. }) => Ok(None),
    }
}

/// Parse the `kex_algorithms` name-list from an SSH2 `SSH_MSG_KEXINIT` payload.
///
/// RFC 4253 §7.1 layout:
/// `[msg_type: 1 (= 20)][cookie: 16][kex_algorithms_len: 4 BE][kex_algorithms: N ASCII]`
pub fn parse_kexinit_algorithms(packet_payload: &[u8]) -> Result<Vec<String>> {
    const HEADER_LEN: usize = 1 + 16 + 4;
    ensure!(
        packet_payload.len() >= HEADER_LEN,
        "truncated SSH_MSG_KEXINIT payload: {} bytes (need at least {HEADER_LEN})",
        packet_payload.len()
    );
    ensure!(
        packet_payload[0] == SSH_MSG_KEXINIT,
        "unexpected SSH message type {} (expected SSH_MSG_KEXINIT = {SSH_MSG_KEXINIT})",
        packet_payload[0]
    );

    let len_bytes: [u8; 4] = packet_payload[17..21]
        .try_into()
        .map_err(|_| anyhow::anyhow!("invalid kex_algorithms length field"))?;
    let list_len = u32::from_be_bytes(len_bytes) as usize;
    ensure!(
        list_len <= MAX_KEXINIT_NAMELIST_LEN,
        "kex_algorithms name-list exceeds safety cap ({list_len} bytes)"
    );

    let end = HEADER_LEN
        .checked_add(list_len)
        .ok_or_else(|| anyhow::anyhow!("kex_algorithms length overflow"))?;
    let list_bytes = packet_payload.get(HEADER_LEN..end).ok_or_else(|| {
        anyhow::anyhow!(
            "truncated kex_algorithms name-list: need {end} bytes, got {}",
            packet_payload.len()
        )
    })?;

    let raw = std::str::from_utf8(list_bytes)
        .map_err(|_| anyhow::anyhow!("kex_algorithms name-list is not valid UTF-8/ASCII"))?;
    Ok(raw
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_kexinit(algs: &str) -> Vec<u8> {
        let mut p = Vec::with_capacity(1 + 16 + 4 + algs.len());
        p.push(SSH_MSG_KEXINIT);
        p.extend_from_slice(&[0xab; 16]);
        p.extend_from_slice(&(algs.len() as u32).to_be_bytes());
        p.extend_from_slice(algs.as_bytes());
        p
    }

    #[test]
    fn policy_parse_and_display_round_trip() {
        for p in [
            PqcPolicy::Prefer,
            PqcPolicy::Require,
            PqcPolicy::WarnClassical,
        ] {
            assert_eq!(PqcPolicy::from_str(&p.to_string()).unwrap(), p);
        }
        assert_eq!(PqcPolicy::default(), PqcPolicy::Prefer);
        assert!(PqcPolicy::from_str("bogus").is_err());
    }

    #[test]
    fn classify_kex_recognizes_all_pq_variants() {
        for alg in PQ_KEX_ALGORITHMS {
            assert!(classify_kex(alg).is_post_quantum(), "expected PQ for {alg}");
        }
        assert_eq!(
            classify_kex("curve25519-sha256"),
            KexClassification::Classical {
                algorithm: "curve25519-sha256".to_string()
            }
        );
        assert_eq!(classify_kex("  "), KexClassification::Unknown);
    }

    #[test]
    fn openssh_args_fail_closed_under_require() {
        let require_args = openssh_kex_args(PqcPolicy::Require);
        assert_eq!(require_args[0], "-o");
        let list = require_args[1].strip_prefix("KexAlgorithms=").unwrap();
        assert!(!list.contains("curve25519-sha256"));
        for alg in list.split(',') {
            assert!(classify_kex(alg).is_post_quantum());
        }

        let prefer_args = openssh_kex_args(PqcPolicy::Prefer);
        assert!(prefer_args[1].contains("mlkem768x25519-sha256"));
        assert!(prefer_args[1].contains("curve25519-sha256"));
    }

    #[test]
    fn enforce_policy_handles_all_combinations() {
        let pq = classify_kex("mlkem768x25519-sha256");
        let classical = classify_kex("curve25519-sha256");
        assert!(enforce_policy(PqcPolicy::Require, &pq).unwrap().is_none());
        assert!(enforce_policy(PqcPolicy::Require, &classical).is_err());
        assert!(enforce_policy(PqcPolicy::Require, &KexClassification::Unknown).is_err());
        assert!(
            enforce_policy(PqcPolicy::WarnClassical, &classical)
                .unwrap()
                .is_some()
        );
        assert!(
            enforce_policy(PqcPolicy::WarnClassical, &pq)
                .unwrap()
                .is_none()
        );
        assert!(
            enforce_policy(PqcPolicy::Prefer, &classical)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn parse_kexinit_handles_valid_and_truncated_packets() {
        let payload = build_kexinit("mlkem768x25519-sha256,curve25519-sha256");
        let algs = parse_kexinit_algorithms(&payload).unwrap();
        assert_eq!(algs, vec!["mlkem768x25519-sha256", "curve25519-sha256"]);

        assert!(parse_kexinit_algorithms(&[]).is_err());
        assert!(parse_kexinit_algorithms(&[SSH_MSG_KEXINIT; 10]).is_err());
        assert!(parse_kexinit_algorithms(&payload[..payload.len() - 1]).is_err());

        let mut wrong_type = payload;
        wrong_type[0] = 21;
        assert!(parse_kexinit_algorithms(&wrong_type).is_err());
    }
}
