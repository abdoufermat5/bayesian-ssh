//! Local signed hash-chained AI audit log (AuditSink) and Teams forwarding hook.
//!
//! One JSONL file, `<ai_dir>/audit/events.jsonl`; each line is
//! `{seq, ts, event, prev_hash, hash, sig}`. `hash` is SHA-256 over
//! `seq \n ts \n canonical event JSON \n prev_hash`, `sig` is an Ed25519
//! signature of the hash hex by the local audit key (`audit/device.key`).
//!
//! Pruning (`super::prune`) keeps the chain verifiable without the pruned events:
//!
//! * a pruned entry stays as a **stub**: same `seq, ts, prev_hash, hash, sig`, `event: null`
//!   and `pruned: true`. The signature covers the hash, so it still verifies; only the hash
//!   itself can no longer be recomputed;
//! * the leading run of stubs is dropped from the file and replaced by `audit/anchor.json`,
//!   `{seq, hash, pruned_at, sig}`, signed over `anchor\n{seq}\n{hash}`. Verification starts
//!   after the anchor;
//! * every rewrite happens under the same exclusive lock as [`LocalAudit::append`], through a
//!   temp file and a rename. The rename swaps the inode, so a writer that was waiting for the
//!   lock re-checks that its handle is still the file at the path and reopens it if not.

use super::types::{AiEvent, AuditSink};
use crate::config::AppConfig;
use anyhow::{Context, Result};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// `prev_hash` of the first entry.
pub const GENESIS_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// One line of the log, event kept as raw JSON so the hash can be re-checked exactly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawEntry {
    pub seq: u64,
    /// RFC 3339 UTC.
    pub ts: String,
    /// `null` in a stub.
    pub event: serde_json::Value,
    pub prev_hash: String,
    pub hash: String,
    pub sig: String,
    /// A stub: the event was pruned, the chain links and the signature are kept.
    #[serde(default, skip_serializing_if = "is_false")]
    pub pruned: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// Where the chain resumes after pruned entries were dropped from the front of the log.
/// `sig` signs `anchor\n{seq}\n{hash}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Anchor {
    /// Sequence number of the last dropped entry.
    pub seq: u64,
    /// Its hash: the `prev_hash` of the first entry left in the log.
    pub hash: String,
    /// RFC 3339 UTC.
    pub pruned_at: String,
    pub sig: String,
}

/// One line of the log with its exact text.
#[derive(Debug, Clone)]
pub(super) struct LogLine {
    pub text: String,
    pub entry: RawEntry,
}

/// One log entry with the event decoded.
#[derive(Debug, Clone, PartialEq)]
pub struct AuditEntry {
    pub seq: u64,
    pub ts: String,
    pub event: AiEvent,
    pub hash: String,
}

/// Result of `verify`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifyReport {
    pub entries: u64,
    pub ok: bool,
    /// Sequence number of the first bad entry.
    pub first_bad: Option<u64>,
    pub error: Option<String>,
}

pub fn audit_dir(config: &AppConfig) -> PathBuf {
    super::ai_dir(config).join("audit")
}

pub fn events_path(config: &AppConfig) -> PathBuf {
    audit_dir(config).join("events.jsonl")
}

/// `<audit dir>/anchor.json`.
pub fn anchor_path(config: &AppConfig) -> PathBuf {
    audit_dir(config).join("anchor.json")
}

fn key_path(dir: &Path) -> PathBuf {
    dir.join("device.key")
}

fn pub_path(dir: &Path) -> PathBuf {
    dir.join("device.pub")
}

mod chain;
mod io;

pub use chain::{LocalAudit, verify};
use chain::{anchor_message, hex, load_key};
pub use io::read_entries;
use io::{
    LockKind, WriteMode, ensure_dir, last_line, lock_log, open_private, read_anchor, snapshot,
};
pub(super) use io::{LockedLog, read_lines};

#[cfg(test)]
mod tests;
