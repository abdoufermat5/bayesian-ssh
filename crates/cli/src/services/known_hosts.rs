//! Known-hosts parser and verifier.
//!
//! Supports both plain (`hostname key-type base64-key`) and hashed
//! (`|1|base64-salt|base64-hash`) entries as written by OpenSSH.

use base64::{Engine, engine::general_purpose::STANDARD as B64};
use hmac::{Hmac, Mac};
use sha1::Digest;
use sha2::Sha256;
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::SystemTime;
use thiserror::Error;

type HmacSha1 = Hmac<sha1::Sha1>;

#[derive(Debug, Error)]
pub enum KnownHostsError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error(
        "host key mismatch for {host}: remote key has fingerprint {remote_fp}, stored is {stored_fp}"
    )]
    KeyMismatch {
        host: String,
        remote_fp: String,
        stored_fp: String,
    },
    #[error("base64 decode error: {0}")]
    Base64(#[from] base64::DecodeError),
}

/// Result of checking a host key against known_hosts.
#[derive(Debug, PartialEq)]
pub enum CheckResult {
    /// Host is known and key matches.
    KnownGood,
    /// Host is not in the file (new host).
    Unknown,
    /// Host is known but the key has changed — likely MITM.
    Mismatch {
        stored_fp: String,
        remote_fp: String,
    },
    /// The presented key is listed under a `@revoked` marker. Must never be
    /// accepted, regardless of the host-key-checking policy.
    Revoked { remote_fp: String },
}

/// Parsed entry from a known_hosts file.
#[derive(Debug, Clone)]
struct KnownEntry {
    /// Raw marker field (e.g. `@revoked`, `@cert-authority`) — empty if absent.
    marker: String,
    /// Positive canonical host patterns for matching (already decoded if hashed).
    patterns: Vec<HostPattern>,
    /// Negated (`!pattern`) exclusions: if any matches, the entry does not apply.
    negated: Vec<HostPattern>,
    key_type: String,
    key_bytes: Vec<u8>,
}

impl KnownEntry {
    fn matches_host(&self, canonical_host: &str) -> bool {
        self.patterns.iter().any(|p| p.matches(canonical_host))
            && !self.negated.iter().any(|p| p.matches(canonical_host))
    }
}

#[derive(Debug, Clone)]
enum HostPattern {
    Plain(String),
    Hashed { salt: Vec<u8>, hash: Vec<u8> },
}

impl HostPattern {
    /// OpenSSH semantics: entries for non-default ports are stored as
    /// `[host]:port`, and only that canonical form is matched.
    fn matches(&self, canonical_host: &str) -> bool {
        match self {
            HostPattern::Plain(p) => glob_match(p, canonical_host),
            HostPattern::Hashed { salt, hash } => {
                hmac_sha1_matches(salt, hash, canonical_host.as_bytes())
            }
        }
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// Process-wide mtime/size cache for parsed known_hosts files
// ──────────────────────────────────────────────────────────────────────────────

const MAX_CACHED_FILES: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileStamp {
    modified: SystemTime,
    len: u64,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}

impl FileStamp {
    fn from_metadata(meta: &fs::Metadata) -> Option<Self> {
        let modified = meta.modified().ok()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Some(Self {
                modified,
                len: meta.len(),
                dev: meta.dev(),
                ino: meta.ino(),
            })
        }
        #[cfg(not(unix))]
        {
            Some(Self {
                modified,
                len: meta.len(),
            })
        }
    }
}

type EntryList = Arc<Vec<KnownEntry>>;

struct CachedKnownHosts {
    stamp: FileStamp,
    entries: EntryList,
}

struct LoadedEntries {
    entries: EntryList,
    #[cfg_attr(not(test), expect(dead_code, reason = "inspected by cache unit tests"))]
    cache_hit: bool,
}

fn known_hosts_cache() -> &'static RwLock<HashMap<PathBuf, CachedKnownHosts>> {
    static CACHE: OnceLock<RwLock<HashMap<PathBuf, CachedKnownHosts>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn cache_key(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn invalidate_cache(path: &Path) {
    let key = cache_key(path);
    let mut cache = known_hosts_cache()
        .write()
        .unwrap_or_else(|e| e.into_inner());
    cache.remove(&key);
    if key != path {
        cache.remove(path);
    }
}

fn parse_file(file: fs::File) -> Result<Vec<KnownEntry>, KnownHostsError> {
    let mut entries = Vec::new();
    for line in BufReader::new(file).lines() {
        let line = line?;
        if let Some(entry) = parse_entry(&line) {
            entries.push(entry);
        }
    }
    Ok(entries)
}

/// Load parsed entries for `path`, reusing the cached parse when the file's
/// `(mtime, len[, dev, ino])` stamp is unchanged.
fn load_entries_with_hit(path: &Path) -> Result<Option<LoadedEntries>, KnownHostsError> {
    let meta = match fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(KnownHostsError::Io(e)),
    };

    let key = cache_key(path);
    if let Some(stamp) = FileStamp::from_metadata(&meta) {
        let cache = known_hosts_cache()
            .read()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(cached) = cache.get(&key)
            && cached.stamp == stamp
        {
            return Ok(Some(LoadedEntries {
                entries: Arc::clone(&cached.entries),
                cache_hit: true,
            }));
        }
    }

    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(KnownHostsError::Io(e)),
    };
    let open_stamp = file
        .metadata()
        .ok()
        .and_then(|m| FileStamp::from_metadata(&m));
    let entries = Arc::new(parse_file(file)?);

    if let Some(stamp) = open_stamp {
        let mut cache = known_hosts_cache()
            .write()
            .unwrap_or_else(|e| e.into_inner());
        if cache.len() >= MAX_CACHED_FILES && !cache.contains_key(&key) {
            cache.clear();
        }
        cache.insert(
            key,
            CachedKnownHosts {
                stamp,
                entries: Arc::clone(&entries),
            },
        );
    }

    Ok(Some(LoadedEntries {
        entries,
        cache_hit: false,
    }))
}

fn canonical_hostport(host: &str, port: u16) -> String {
    let host = host.to_ascii_lowercase();
    if port == 22 {
        host
    } else {
        format!("[{host}]:{port}")
    }
}

fn hmac_sha1_matches(salt: &[u8], expected_hash: &[u8], data: &[u8]) -> bool {
    let mut mac = HmacSha1::new_from_slice(salt).expect("HMAC accepts any key length");
    mac.update(data);
    mac.verify_slice(expected_hash).is_ok()
}

/// Minimal glob: only `*` wildcard (no `?`, no charset).
fn glob_match(pattern: &str, text: &str) -> bool {
    if let Some(star) = pattern.find('*') {
        let prefix = &pattern[..star];
        let suffix = &pattern[star + 1..];
        text.starts_with(prefix)
            && text.ends_with(suffix)
            && text.len() >= prefix.len() + suffix.len()
    } else {
        pattern == text
    }
}

fn parse_entry(line: &str) -> Option<KnownEntry> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }

    // OpenSSH separates fields with any run of spaces/tabs.
    let mut parts = line.split_whitespace();

    let (marker, host_field) = {
        let first = parts.next()?;
        if first.starts_with('@') {
            (first.to_string(), parts.next()?.to_string())
        } else {
            (String::new(), first.to_string())
        }
    };

    let key_type = parts.next()?.to_string();
    let key_b64 = parts.next()?;
    let key_bytes = B64.decode(key_b64).ok()?;

    let mut patterns = Vec::new();
    let mut negated = Vec::new();
    for raw in host_field.split(',') {
        let trimmed = raw.trim();
        if let Some(neg) = trimmed.strip_prefix('!') {
            if let Some(p) = parse_host_pattern(neg) {
                negated.push(p);
            }
        } else if let Some(p) = parse_host_pattern(trimmed) {
            patterns.push(p);
        }
    }

    if patterns.is_empty() {
        return None;
    }

    Some(KnownEntry {
        marker,
        patterns,
        negated,
        key_type,
        key_bytes,
    })
}

fn parse_host_pattern(pattern: &str) -> Option<HostPattern> {
    if pattern.is_empty() {
        return None;
    }
    if let Some(rest) = pattern.strip_prefix("|1|") {
        // |1|base64-salt|base64-hash
        let mut it = rest.splitn(2, '|');
        let salt = B64.decode(it.next()?).ok()?;
        let hash = B64.decode(it.next()?).ok()?;
        Some(HostPattern::Hashed { salt, hash })
    } else {
        Some(HostPattern::Plain(pattern.to_ascii_lowercase()))
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// Public API
// ──────────────────────────────────────────────────────────────────────────────

/// Return the default path: `~/.ssh/known_hosts`.
pub fn default_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("/root"))
        .join(".ssh")
        .join("known_hosts")
}

/// Check whether `(hostname, port, key_type, key_bytes)` matches what is stored.
///
/// `key_type` must be the key *blob* algorithm as written in known_hosts
/// (e.g. `ssh-rsa`), not a signature algorithm such as `rsa-sha2-512`; use
/// [`blob_key_type`] to derive it from the wire-format key.
///
/// Returns:
/// - `CheckResult::Revoked`     — the key is listed under `@revoked`
/// - `CheckResult::KnownGood`   — an entry for this host/type has this key
/// - `CheckResult::Mismatch`    — entries for this host/type exist, none match (TOFU violation)
/// - `CheckResult::Unknown`     — no matching host/type entry at all
pub fn check(
    path: &Path,
    hostname: &str,
    port: u16,
    key_type: &str,
    key_bytes: &[u8],
) -> Result<CheckResult, KnownHostsError> {
    let remote_fp = fingerprint_sha256(key_bytes);

    let Some(loaded) = load_entries_with_hit(path)? else {
        return Ok(CheckResult::Unknown);
    };
    let entries = loaded.entries;

    let canonical = canonical_hostport(hostname, port);

    // Scan all entries: a host may legitimately have several entries for
    // the same key type (rotation, hashed + plain), and a `@revoked` line
    // later in the file must still win over an earlier match.
    let mut known_good = false;
    let mut stored_fp: Option<String> = None;
    let mut other_type_fp: Option<String> = None;
    for entry in entries.iter() {
        if !entry.matches_host(&canonical) {
            continue;
        }

        match entry.marker.as_str() {
            "@revoked" => {
                if entry.key_bytes == key_bytes {
                    return Ok(CheckResult::Revoked { remote_fp });
                }
            }
            // `@cert-authority` lines hold CA keys, not host keys; host
            // certificates are not supported, so they neither vouch for nor
            // contradict a plain host key.
            "" => {
                if entry.key_type == key_type {
                    if entry.key_bytes == key_bytes {
                        known_good = true;
                    } else if stored_fp.is_none() {
                        stored_fp = Some(fingerprint_sha256(&entry.key_bytes));
                    }
                } else if other_type_fp.is_none() {
                    other_type_fp = Some(fingerprint_sha256(&entry.key_bytes));
                }
            }
            _ => {}
        }
    }

    Ok(match (known_good, stored_fp.or(other_type_fp)) {
        (true, _) => CheckResult::KnownGood,
        (false, Some(stored_fp)) => CheckResult::Mismatch {
            stored_fp,
            remote_fp,
        },
        (false, None) => CheckResult::Unknown,
    })
}

/// Extract the key algorithm name (first SSH `string`) from a wire-format
/// public key blob, e.g. `ssh-rsa` / `ssh-ed25519` / `ecdsa-sha2-nistp256`.
pub fn blob_key_type(key_bytes: &[u8]) -> Option<&str> {
    let len_bytes: [u8; 4] = key_bytes.get(..4)?.try_into().ok()?;
    let len = u32::from_be_bytes(len_bytes) as usize;
    let name = key_bytes.get(4..4usize.checked_add(len)?)?;
    std::str::from_utf8(name).ok()
}

/// Append a new plain-text entry to `path` (TOFU accept-new).
pub fn append(
    path: &Path,
    hostname: &str,
    port: u16,
    key_type: &str,
    key_bytes: &[u8],
) -> Result<(), KnownHostsError> {
    if hostname.is_empty()
        || key_type.is_empty()
        || hostname
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == ',')
        || key_type
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(KnownHostsError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid hostname or key type for known_hosts entry",
        )));
    }
    // Ensure parent directory exists (0700, as OpenSSH expects for ~/.ssh)
    if let Some(parent) = path.parent() {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)?;
    }

    let mut open_opts = fs::OpenOptions::new();
    open_opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open_opts.mode(0o600);
    }
    let mut file = open_opts.open(path)?;
    let host_field = canonical_hostport(hostname, port);
    let key_b64 = B64.encode(key_bytes);
    writeln!(file, "{host_field} {key_type} {key_b64}")?;
    drop(file);
    invalidate_cache(path);
    Ok(())
}

/// SHA-256 fingerprint in the `SHA256:<base64>` format shown by OpenSSH.
pub fn fingerprint_sha256(key_bytes: &[u8]) -> String {
    let digest = Sha256::digest(key_bytes);
    let encoded = B64.encode(digest);
    // OpenSSH omits trailing `=`
    format!("SHA256:{}", encoded.trim_end_matches('='))
}

#[cfg(test)]
mod tests;
