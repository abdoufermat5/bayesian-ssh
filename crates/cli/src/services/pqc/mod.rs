//! Post-quantum cryptography services for Bayesian SSH v3.
//!
//! Provides:
//! - [`envelope`]: Hybrid ML-KEM-768 + X25519 key wrapping (v2) with v1 unwrap compatibility.
//! - [`signature`]: Hybrid Ed25519 + ML-DSA-65 signatures and hash-chained audit verification.
//! - [`ssh_kex`]: OpenSSH PQ KEX policies, classification, and `SSH_MSG_KEXINIT` parsing.
//! - [`audit`]: Fleet-wide SSH PQ KEX readiness probing and reporting.

pub mod audit;
pub mod envelope;
pub mod signature;
pub mod ssh_kex;

pub use audit::{FleetPqcReport, PqcProbeResult, probe_host_kex, summarize_fleet};
pub use envelope::{
    EnvelopeVersion, HybridRecipientKeypair, HybridRecipientPublicKey, detect_envelope_version,
    unwrap_key_compat, unwrap_key_v2, wrap_key_v2,
};
pub use signature::{
    AUDIT_GENESIS_HASH, ChainedAuditEntry, HybridSignature, HybridSigningKeypair,
    HybridVerifyingKey, verify_audit_chain,
};
pub use ssh_kex::{
    KexClassification, PREFERRED_OPENSSH_KEX, PqcPolicy, REQUIRE_PQ_OPENSSH_KEX, classify_kex,
    enforce_policy, openssh_kex_args, parse_kexinit_algorithms,
};
