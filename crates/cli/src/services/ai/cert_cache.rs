//! In-memory `Zeroizing` cache for decrypted sealed CA private keys.
//!
//! Opening `ca_ed25519.sealed` runs Argon2id (64 MiB, 50-300 ms). Caching the
//! decrypted OpenSSH key material inside [`Zeroizing`] avoids repeating Argon2id
//! on every certified or jailed-as-agent command while invalidating immediately
//! if the sealed file changes on disk, the passphrase differs, or the entry goes
//! idle past [`CA_CACHE_TTL`].

use super::cert::{self, CA_PASSPHRASE_ENV, IssuedCert};
use crate::config::AppConfig;
use crate::services::crypto;
use anyhow::{Context, Result, anyhow, bail};
use rand::RngCore;
use russh::keys::ssh_key::PrivateKey;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};
use zeroize::Zeroizing;

/// Idle time before cached decrypted CA key material is evicted and zeroized.
pub(crate) const CA_CACHE_TTL: Duration = Duration::from_secs(10 * 60);

/// Maximum number of distinct CA paths cached in one process.
const MAX_CACHED_KEYS: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
struct CaCacheKey {
    path: PathBuf,
    mtime: Option<SystemTime>,
    len: u64,
    blob_sha256: [u8; 32],
    pass_fp: [u8; 32],
}

struct CachedCaEntry {
    key: CaCacheKey,
    pem: Zeroizing<Vec<u8>>,
    last_used: Instant,
}

static CA_CACHE: OnceLock<Mutex<HashMap<PathBuf, CachedCaEntry>>> = OnceLock::new();
static PASS_SALT: OnceLock<[u8; 32]> = OnceLock::new();

#[cfg(test)]
static DECRYPTS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Record one Argon2id decrypt of `path`, so tests count only their own CA files
/// while other tests decrypt theirs in parallel.
#[cfg(test)]
fn note_decrypt(path: &Path) {
    DECRYPTS.lock().unwrap().push(path.to_path_buf());
}

fn cache() -> &'static Mutex<HashMap<PathBuf, CachedCaEntry>> {
    CA_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn passphrase_fingerprint(passphrase: &str) -> [u8; 32] {
    let salt = PASS_SALT.get_or_init(|| {
        let mut buf = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut buf);
        buf
    });
    let mut hasher = Sha256::new();
    hasher.update(salt);
    hasher.update(passphrase.as_bytes());
    hasher.finalize().into()
}

fn read_sealed_key_and_blob(path: &Path, passphrase: &str) -> Result<(CaCacheKey, Vec<u8>)> {
    let meta = std::fs::metadata(path).with_context(|| format!("stat {}", path.display()))?;
    let blob = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
    let blob_sha256: [u8; 32] = Sha256::digest(&blob).into();
    let key = CaCacheKey {
        path: path.to_path_buf(),
        mtime: meta.modified().ok(),
        len: meta.len(),
        blob_sha256,
        pass_fp: passphrase_fingerprint(passphrase),
    };
    Ok((key, blob))
}

fn lookup_cached(key: &CaCacheKey, now: Instant, ttl: Duration) -> Option<Zeroizing<Vec<u8>>> {
    let mut map = cache().lock().ok()?;
    match map.get_mut(&key.path) {
        Some(entry)
            if entry.key == *key && now.saturating_duration_since(entry.last_used) <= ttl =>
        {
            entry.last_used = now;
            Some(entry.pem.clone())
        }
        Some(_) => {
            // File changed, passphrase differed, or idle TTL elapsed: evict and zeroize now.
            map.remove(&key.path);
            None
        }
        None => None,
    }
}

fn store_cached(key: CaCacheKey, pem: Zeroizing<Vec<u8>>, now: Instant, ttl: Duration) {
    if let Ok(mut map) = cache().lock() {
        map.retain(|_, entry| now.saturating_duration_since(entry.last_used) <= ttl);
        if map.len() >= MAX_CACHED_KEYS
            && !map.contains_key(&key.path)
            && let Some(oldest) = map
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(p, _)| p.clone())
        {
            map.remove(&oldest);
        }
        let path = key.path.clone();
        map.insert(
            path,
            CachedCaEntry {
                key,
                pem,
                last_used: now,
            },
        );
    }
}

fn load_sealed_pem_at(
    path: &Path,
    passphrase: &str,
    now: Instant,
    ttl: Duration,
) -> Result<Zeroizing<Vec<u8>>> {
    let (key, blob) = read_sealed_key_and_blob(path, passphrase)?;
    if let Some(pem) = lookup_cached(&key, now, ttl) {
        return Ok(pem);
    }
    #[cfg(test)]
    note_decrypt(path);
    let pem = Zeroizing::new(
        crypto::decrypt_data(&blob, passphrase)
            .context("could not open the CA key (wrong passphrase?)")?,
    );
    store_cached(key, pem.clone(), now, ttl);
    Ok(pem)
}

/// Load and decrypt `path` using the in-memory `Zeroizing` cache (sync path).
pub(super) fn load_sealed_pem(path: &Path, passphrase: &str) -> Result<Zeroizing<Vec<u8>>> {
    load_sealed_pem_at(path, passphrase, Instant::now(), CA_CACHE_TTL)
}

/// Drop all cached decrypted CA keys (zeroizing their memory).
#[cfg(test)]
pub(crate) fn clear_cache() {
    if let Ok(mut map) = cache().lock() {
        map.clear();
    }
}

/// Remove a single CA path from the cache.
pub(super) fn invalidate_path(path: &Path) {
    if let Ok(mut map) = cache().lock() {
        map.remove(path);
    }
}

pub(super) fn parse_ca_pem(pem: &[u8]) -> Result<PrivateKey> {
    let key = PrivateKey::from_openssh(pem).map_err(|e| anyhow!("CA key is corrupt: {e}"))?;
    if key.is_encrypted() {
        bail!("the CA key file is passphrase-encrypted; bssh expects its own sealed format");
    }
    Ok(key)
}

async fn load_ca_async_with(config: &AppConfig, passphrase: Option<String>) -> Result<PrivateKey> {
    let sealed = cert::sealed_path(config);
    if sealed.is_file() {
        let pass = passphrase
            .filter(|p| !p.is_empty())
            .map(Zeroizing::new)
            .ok_or_else(|| {
                anyhow!("the CA key is sealed: set {CA_PASSPHRASE_ENV} so bssh can open it")
            })?;
        let now = Instant::now();
        let (key, blob) = read_sealed_key_and_blob(&sealed, &pass)?;
        let pem = if let Some(cached) = lookup_cached(&key, now, CA_CACHE_TTL) {
            cached
        } else {
            let pass_for_worker = pass.clone();
            #[cfg(test)]
            let counted = sealed.clone();
            let pem = tokio::task::spawn_blocking(move || {
                #[cfg(test)]
                note_decrypt(&counted);
                crypto::decrypt_data(&blob, &pass_for_worker)
                    .context("could not open the CA key (wrong passphrase?)")
                    .map(Zeroizing::new)
            })
            .await
            .map_err(|e| anyhow!("CA key decrypt task failed: {e}"))??;
            store_cached(key, pem.clone(), Instant::now(), CA_CACHE_TTL);
            pem
        };
        parse_ca_pem(&pem)
    } else {
        cert::load_plain_ca(config)
    }
}

/// Async version of [`cert::issue`]: hits the in-memory `Zeroizing` cache on warm calls
/// and runs cold Argon2id decryption on [`tokio::task::spawn_blocking`].
pub async fn issue_async(
    config: &AppConfig,
    force_command: &str,
    ttl: Duration,
    source_address: Option<&str>,
) -> Result<IssuedCert> {
    let ca = load_ca_async_with(config, std::env::var(CA_PASSPHRASE_ENV).ok()).await?;
    cert::issue_with_ca(&ca, force_command, ttl, source_address, SystemTime::now())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decrypts_of(path: &Path) -> usize {
        DECRYPTS
            .lock()
            .unwrap()
            .iter()
            .filter(|p| *p == path)
            .count()
    }

    // Serialize the tests that clear the shared cache.
    static TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    fn config_in(dir: &Path) -> AppConfig {
        AppConfig {
            database_path: dir.join("env").join("bssh.db"),
            ..AppConfig::default()
        }
    }

    #[test]
    fn sealed_ca_cache_hit_and_invalidation_on_passphrase_file_and_ttl() {
        let _guard = TEST_LOCK.blocking_lock();
        clear_cache();

        let tmp = tempfile::tempdir().unwrap();
        let config = config_in(tmp.path());
        cert::init_ca(&config, Some("pass-one")).expect("init sealed ca");
        let sealed = cert::sealed_path(&config);
        let t0 = Instant::now();

        let before = decrypts_of(&sealed);
        let pem1 = load_sealed_pem_at(&sealed, "pass-one", t0, CA_CACHE_TTL).expect("cold decrypt");
        assert_eq!(decrypts_of(&sealed), before + 1);

        // Warm hit does not invoke Argon2id again.
        let pem2 = load_sealed_pem_at(
            &sealed,
            "pass-one",
            t0 + Duration::from_secs(30),
            CA_CACHE_TTL,
        )
        .expect("warm cache hit");
        assert_eq!(decrypts_of(&sealed), before + 1);
        assert_eq!(&*pem1, &*pem2);

        // Wrong passphrase must never reuse cached plaintext and evicts the entry.
        assert!(
            load_sealed_pem_at(
                &sealed,
                "wrong-pass",
                t0 + Duration::from_secs(31),
                CA_CACHE_TTL
            )
            .is_err()
        );
        assert_eq!(decrypts_of(&sealed), before + 2);

        // Re-populate cache, then test idle TTL expiry.
        let _ = load_sealed_pem_at(
            &sealed,
            "pass-one",
            t0 + Duration::from_secs(32),
            CA_CACHE_TTL,
        )
        .expect("repopulate");
        assert_eq!(decrypts_of(&sealed), before + 3);

        let expired_at = t0 + Duration::from_secs(32) + CA_CACHE_TTL + Duration::from_secs(1);
        let _ = load_sealed_pem_at(&sealed, "pass-one", expired_at, CA_CACHE_TTL)
            .expect("re-decrypt after idle ttl");
        assert_eq!(decrypts_of(&sealed), before + 4);

        // Replacing the sealed file on disk invalidates immediately even at the same instant.
        let new_sealed = crypto::encrypt_data(&pem1, "pass-two").expect("re-encrypt");
        std::fs::write(&sealed, new_sealed).unwrap();
        assert!(load_sealed_pem_at(&sealed, "pass-one", expired_at, CA_CACHE_TTL).is_err());
        let pem3 = load_sealed_pem_at(&sealed, "pass-two", expired_at, CA_CACHE_TTL)
            .expect("decrypt new sealed file");
        assert_eq!(&*pem1, &*pem3);

        // Explicit cache clear forces re-decryption.
        clear_cache();
        let before_clear = decrypts_of(&sealed);
        let _ = load_sealed_pem_at(&sealed, "pass-two", expired_at, CA_CACHE_TTL)
            .expect("decrypt after clear");
        assert_eq!(decrypts_of(&sealed), before_clear + 1);
    }

    #[tokio::test]
    async fn async_sealed_ca_load_uses_spawn_blocking_cold_and_cache_warm() {
        let _guard = TEST_LOCK.lock().await;
        clear_cache();

        let tmp = tempfile::tempdir().unwrap();
        let config = config_in(tmp.path());
        let pub_line = cert::init_ca(&config, Some("async-secret")).expect("init sealed ca");
        let sealed = cert::sealed_path(&config);

        let before = decrypts_of(&sealed);
        let ca1 = load_ca_async_with(&config, Some("async-secret".into()))
            .await
            .expect("cold async load");
        assert_eq!(decrypts_of(&sealed), before + 1);

        let ca2 = load_ca_async_with(&config, Some("async-secret".into()))
            .await
            .expect("warm async load");
        assert_eq!(decrypts_of(&sealed), before + 1);
        assert_eq!(
            ca1.public_key().to_openssh().unwrap(),
            ca2.public_key().to_openssh().unwrap()
        );
        assert_eq!(ca1.public_key().to_openssh().unwrap(), pub_line);
    }
}
