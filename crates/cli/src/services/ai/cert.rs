//! Local user CA and approval-bound short-lived certificates (force-command).
//!
//!
//! The CA is one Ed25519 key under `<ai_dir>/ca/`. Hosts trust its public half (`bssh ai ca
//! trust`). For each run or approved step bssh mints a fresh Ed25519 key and a certificate
//! for the `bssh-agent` principal whose `force-command` is the exact command, with no
//! extensions: no PTY, no forwarding, no agent. Both live in memory only.
//!
//! The CA private key is sealed with `services/crypto.rs` (AES-256-GCM, Argon2id) when
//! `BSSH_AI_CA_PASSPHRASE` is set at `ca init`. The MCP server and the gateway have no
//! terminal, so a prompted passphrase can't work for them; the environment variable is the
//! only non-interactive input of the local scheme. Without it the key is stored as an
//! OpenSSH key file with mode 0600 in a 0700 directory, and `issue` refuses to read it if
//! its mode ever becomes wider.

use crate::config::AppConfig;
use crate::services::crypto;
use anyhow::{Context, Result, anyhow, bail};
use rand::RngCore;
use russh::keys::ssh_key::certificate::{Builder, CertType};
use russh::keys::ssh_key::private::Ed25519Keypair;
use russh::keys::ssh_key::{Certificate, HashAlg, LineEnding, PrivateKey, PublicKey};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use zeroize::Zeroizing;

pub const AGENT_PRINCIPAL: &str = "bssh-agent";

/// Environment variable holding the passphrase that seals the CA key.
pub const CA_PASSPHRASE_ENV: &str = "BSSH_AI_CA_PASSPHRASE";

/// Longest certificate lifetime `issue` accepts (design 7.3: reads for a run, at most 1 h).
pub const MAX_CERT_TTL: Duration = Duration::from_secs(3600);

/// Certificates start this long before now, so host clock skew doesn't reject them.
const BACKDATE: Duration = Duration::from_secs(5 * 60);

const CA_KEY_FILE: &str = "ca_ed25519";
const CA_SEALED_FILE: &str = "ca_ed25519.sealed";
const CA_PUB_FILE: &str = "ca_ed25519.pub";

/// An ephemeral key plus a certificate signed by the local CA.
pub struct IssuedCert {
    pub private_key_openssh: Zeroizing<String>,
    pub certificate_openssh: String,
    pub key_id: String,
}

impl std::fmt::Debug for IssuedCert {
    // The private key must never reach a log line.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IssuedCert")
            .field("key_id", &self.key_id)
            .finish_non_exhaustive()
    }
}

/// `<ai_dir>/ca/`.
pub fn ca_dir(config: &AppConfig) -> PathBuf {
    super::ai_dir(config).join("ca")
}

pub(super) fn sealed_path(config: &AppConfig) -> PathBuf {
    ca_dir(config).join(CA_SEALED_FILE)
}

fn plain_path(config: &AppConfig) -> PathBuf {
    ca_dir(config).join(CA_KEY_FILE)
}

fn pub_path(config: &AppConfig) -> PathBuf {
    ca_dir(config).join(CA_PUB_FILE)
}

/// Is a local CA initialised (`bssh ai ca init`)?
pub fn ca_available(config: &AppConfig) -> bool {
    pub_path(config).is_file() && (plain_path(config).is_file() || sealed_path(config).is_file())
}

/// Is the CA key sealed with a passphrase?
pub fn ca_sealed(config: &AppConfig) -> bool {
    sealed_path(config).is_file()
}

/// Create the local CA. Returns its public key as an OpenSSH line.
///
/// `passphrase` seals the private key; `None` stores it 0600 (see the module docs).
pub fn init_ca(config: &AppConfig, passphrase: Option<&str>) -> Result<String> {
    if ca_available(config) {
        bail!(
            "a CA already exists in {}; remove that directory first if you want a new one \
             (hosts that trust the old CA will need `bssh ai ca trust` again)",
            ca_dir(config).display()
        );
    }
    let dir = ca_dir(config);
    create_private_dir(&dir)?;

    let mut key = ephemeral_ed25519()?;
    key.set_comment(format!(
        "bssh-ai-ca@{}",
        whoami::fallible::hostname().unwrap_or_default()
    ));
    let pem = key
        .to_openssh(LineEnding::LF)
        .map_err(|e| anyhow!("encode CA key: {e}"))?;

    match passphrase.filter(|p| !p.is_empty()) {
        Some(pass) => {
            let sealed = crypto::encrypt_data(pem.as_bytes(), pass)?;
            let path = sealed_path(config);
            write_private_file(&path, &sealed)?;
            super::cert_cache::invalidate_path(&path);
        }
        None => write_private_file(&plain_path(config), pem.as_bytes())?,
    }
    let pub_line = key
        .public_key()
        .to_openssh()
        .map_err(|e| anyhow!("encode CA public key: {e}"))?;
    std::fs::write(pub_path(config), format!("{pub_line}\n"))
        .with_context(|| format!("write {}", pub_path(config).display()))?;
    Ok(pub_line)
}

/// The CA public key as one OpenSSH line (no trailing newline).
pub fn ca_public_key(config: &AppConfig) -> Result<String> {
    if !ca_available(config) {
        bail!("no local CA yet: run `bssh ai ca init`");
    }
    let line = std::fs::read_to_string(pub_path(config))
        .with_context(|| format!("read {}", pub_path(config).display()))?;
    let line = line.trim().to_string();
    PublicKey::from_openssh(&line).map_err(|e| anyhow!("CA public key is corrupt: {e}"))?;
    Ok(line)
}

/// `SHA256:...` fingerprint of the CA public key.
pub fn ca_fingerprint(config: &AppConfig) -> Result<String> {
    let key = PublicKey::from_openssh(&ca_public_key(config)?)
        .map_err(|e| anyhow!("CA public key is corrupt: {e}"))?;
    Ok(key.fingerprint(HashAlg::Sha256).to_string())
}

/// The base64 body of an OpenSSH public key line (what `authorized_keys`-style greps match).
pub fn key_body(openssh_line: &str) -> Option<&str> {
    openssh_line.split_whitespace().nth(1)
}

fn load_ca(config: &AppConfig) -> Result<PrivateKey> {
    load_ca_with(config, std::env::var(CA_PASSPHRASE_ENV).ok())
}

pub(super) fn load_plain_ca(config: &AppConfig) -> Result<PrivateKey> {
    let path = plain_path(config);
    if !path.is_file() {
        bail!("no local CA yet: run `bssh ai ca init`");
    }
    check_private_mode(&path)?;
    let pem =
        Zeroizing::new(std::fs::read(&path).with_context(|| format!("read {}", path.display()))?);
    super::cert_cache::parse_ca_pem(&pem)
}

/// [`load_ca`] with the [`CA_PASSPHRASE_ENV`] value passed in.
fn load_ca_with(config: &AppConfig, passphrase: Option<String>) -> Result<PrivateKey> {
    let sealed = sealed_path(config);
    if !sealed.is_file() {
        return load_plain_ca(config);
    }
    let pass = passphrase
        .filter(|p| !p.is_empty())
        .map(Zeroizing::new)
        .ok_or_else(|| {
            anyhow!("the CA key is sealed: set {CA_PASSPHRASE_ENV} so bssh can open it")
        })?;
    let pem = super::cert_cache::load_sealed_pem(&sealed, &pass)?;
    super::cert_cache::parse_ca_pem(&pem)
}

/// Issue a certificate for `bssh-agent` with `force-command`, no PTY/forwarding.
///
/// `ttl` is capped at [`MAX_CERT_TTL`]. `source_address` is a comma-separated list of
/// IPs or CIDRs the server accepts the certificate from. What comes out is verified
/// against the CA before it is returned.
pub fn issue(
    config: &AppConfig,
    force_command: &str,
    ttl: Duration,
    source_address: Option<&str>,
) -> Result<IssuedCert> {
    let ca = load_ca(config)?;
    issue_with_ca(&ca, force_command, ttl, source_address, SystemTime::now())
}

/// `issue` with an explicit CA key and clock (tests, and the signer for Teams later).
pub fn issue_with_ca(
    ca: &PrivateKey,
    force_command: &str,
    ttl: Duration,
    source_address: Option<&str>,
    now: SystemTime,
) -> Result<IssuedCert> {
    if force_command.is_empty() || force_command.contains('\0') {
        bail!("force-command must be a non-empty string without NUL");
    }
    if ttl.is_zero() || ttl > MAX_CERT_TTL {
        bail!(
            "certificate lifetime must be between 1s and {}s",
            MAX_CERT_TTL.as_secs()
        );
    }
    if let Some(sa) = source_address {
        validate_source_address(sa)?;
    }

    let now_secs = unix_secs(now)?;
    let valid_after = now_secs.saturating_sub(BACKDATE.as_secs());
    let valid_before = now_secs + ttl.as_secs();

    let eph = ephemeral_ed25519()?;
    let mut nonce = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut nonce);
    let mut serial = [0u8; 8];
    rand::rngs::OsRng.fill_bytes(&mut serial);
    let key_id = format!("bssh:ai:{}", hex(&nonce[..16]));

    let mut builder = Builder::new(
        nonce.to_vec(),
        eph.public_key().key_data().clone(),
        valid_after,
        valid_before,
    )
    .map_err(|e| anyhow!("certificate builder: {e}"))?;
    builder
        .serial(u64::from_be_bytes(serial))
        .and_then(|b| b.cert_type(CertType::User))
        .and_then(|b| b.key_id(key_id.clone()))
        .and_then(|b| b.valid_principal(AGENT_PRINCIPAL))
        .and_then(|b| b.critical_option("force-command", force_command))
        .map_err(|e| anyhow!("certificate fields: {e}"))?;
    if let Some(sa) = source_address {
        builder
            .critical_option("source-address", sa)
            .map_err(|e| anyhow!("certificate fields: {e}"))?;
    }
    let cert = builder
        .sign(ca)
        .map_err(|e| anyhow!("sign certificate: {e}"))?;

    let issued = IssuedCert {
        private_key_openssh: eph
            .to_openssh(LineEnding::LF)
            .map_err(|e| anyhow!("encode ephemeral key: {e}"))?,
        certificate_openssh: cert
            .to_openssh()
            .map_err(|e| anyhow!("encode certificate: {e}"))?,
        key_id,
    };
    verify_issued(
        &issued,
        ca.public_key(),
        force_command,
        source_address,
        ttl,
        now,
    )
    .context("freshly issued certificate failed verification")?;
    Ok(issued)
}

/// Check a certificate the way a host would, plus our own invariants: user certificate,
/// signed by `ca`, principal `bssh-agent` only, exactly the expected critical options,
/// no extensions, made for the ephemeral key, valid now and no longer than `ttl`.
pub fn verify_issued(
    issued: &IssuedCert,
    ca: &PublicKey,
    force_command: &str,
    source_address: Option<&str>,
    ttl: Duration,
    now: SystemTime,
) -> Result<()> {
    let cert = Certificate::from_openssh(&issued.certificate_openssh)
        .map_err(|e| anyhow!("certificate does not parse: {e}"))?;
    let key = PrivateKey::from_openssh(issued.private_key_openssh.as_bytes())
        .map_err(|e| anyhow!("ephemeral key does not parse: {e}"))?;
    let now_secs = unix_secs(now)?;

    cert.verify_signature()
        .map_err(|e| anyhow!("bad signature: {e}"))?;
    cert.validate_at(now_secs, [&ca.fingerprint(HashAlg::Sha256)])
        .map_err(|e| anyhow!("not valid for this CA now: {e}"))?;
    if cert.cert_type() != CertType::User {
        bail!("not a user certificate");
    }
    if cert.key_id() != issued.key_id || !cert.key_id().starts_with("bssh:ai:") {
        bail!("unexpected key id {}", cert.key_id());
    }
    if cert.valid_principals() != [AGENT_PRINCIPAL.to_string()] {
        bail!(
            "unexpected principals {} (expected {AGENT_PRINCIPAL})",
            cert.valid_principals().join(", ")
        );
    }
    let expected_opts = 1 + usize::from(source_address.is_some());
    let opts = cert.critical_options();
    if opts.len() != expected_opts
        || opts.get("force-command").map(String::as_str) != Some(force_command)
        || opts.get("source-address").map(String::as_str) != source_address
    {
        bail!("unexpected critical options");
    }
    if !cert.extensions().is_empty() {
        bail!("certificate carries extensions (pty/forwarding must stay off)");
    }
    if cert.public_key() != key.public_key().key_data() {
        bail!("certificate is not for the ephemeral key");
    }
    if cert.valid_before() > now_secs + ttl.as_secs() {
        bail!("certificate outlives the requested lifetime");
    }
    Ok(())
}

/// `source-address` takes a comma-separated list of IPs and CIDRs.
fn validate_source_address(list: &str) -> Result<()> {
    if list.is_empty() {
        bail!("source-address is empty");
    }
    for item in list.split(',') {
        let (ip, prefix) = match item.split_once('/') {
            Some((ip, p)) => (ip, Some(p)),
            None => (item, None),
        };
        let addr: std::net::IpAddr = ip
            .parse()
            .map_err(|_| anyhow!("source-address entry '{item}' is not an IP or CIDR"))?;
        if let Some(p) = prefix {
            let max = if addr.is_ipv4() { 32 } else { 128 };
            let n: u8 = p
                .parse()
                .map_err(|_| anyhow!("source-address entry '{item}' has a bad prefix"))?;
            if n > max {
                bail!("source-address entry '{item}' has a bad prefix");
            }
        }
    }
    Ok(())
}

/// A fresh Ed25519 key. The seed comes from the OS RNG and never touches the disk.
fn ephemeral_ed25519() -> Result<PrivateKey> {
    let mut seed = Zeroizing::new([0u8; 32]);
    rand::rngs::OsRng.fill_bytes(&mut *seed);
    Ok(PrivateKey::from(Ed25519Keypair::from_seed(&seed)))
}

fn unix_secs(t: SystemTime) -> Result<u64> {
    Ok(t.duration_since(UNIX_EPOCH)
        .map_err(|_| anyhow!("system clock is before 1970"))?
        .as_secs())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(unix)]
fn create_private_dir(dir: &Path) -> Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .with_context(|| format!("create {}", dir.display()))?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
        .with_context(|| format!("chmod {}", dir.display()))
}

#[cfg(not(unix))]
fn create_private_dir(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))
}

#[cfg(unix)]
fn write_private_file(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .with_context(|| format!("create {}", path.display()))?;
    f.write_all(bytes)
        .with_context(|| format!("write {}", path.display()))
}

#[cfg(not(unix))]
fn write_private_file(path: &Path, bytes: &[u8]) -> Result<()> {
    std::fs::write(path, bytes).with_context(|| format!("write {}", path.display()))
}

#[cfg(unix)]
fn check_private_mode(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(path)
        .with_context(|| format!("stat {}", path.display()))?
        .permissions()
        .mode();
    if mode & 0o077 != 0 {
        bail!(
            "{} is readable by others (mode {:o}); run chmod 600 on it",
            path.display(),
            mode & 0o777
        );
    }
    Ok(())
}

#[cfg(not(unix))]
fn check_private_mode(_path: &Path) -> Result<()> {
    Ok(())
}

#[cfg(test)]
#[path = "cert_tests.rs"]
mod tests;
