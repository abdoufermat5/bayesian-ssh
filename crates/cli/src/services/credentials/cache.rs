//! In-memory `Zeroizing` cache for Argon2id + AES-256-GCM encrypted secret files.
//!
//! Opening an encrypted credential/vault file runs Argon2id (64 MiB, 50-300 ms).
//! Caching the decrypted plaintext bytes inside [`Zeroizing`] avoids repeating
//! Argon2id on warm lookups while invalidating immediately if the file changes
//! on disk, the passphrase differs, the cache entry is explicitly invalidated,
//! or the entry goes idle past its TTL.

use crate::services::crypto;
use anyhow::{Context, Result};
use rand::RngCore;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};
use zeroize::Zeroizing;

/// Idle time before cached decrypted secret bytes are evicted and zeroized.
pub(crate) const SECRET_CACHE_TTL: Duration = Duration::from_secs(10 * 60);

/// Shared process-wide cache for [`super::CredentialStore`].
pub(super) static CREDENTIAL_CACHE: SecretFileCache = SecretFileCache::new(SECRET_CACHE_TTL, 64);

#[derive(Debug, Clone, PartialEq, Eq)]
struct CacheKey {
    path: PathBuf,
    mtime: Option<SystemTime>,
    len: u64,
    blob_sha256: [u8; 32],
    pass_fp: [u8; 32],
}

struct CachedEntry {
    key: CacheKey,
    plaintext: Zeroizing<Vec<u8>>,
    last_used: Instant,
}

/// Process-local, zeroizing cache for encrypted secret files on disk.
pub(crate) struct SecretFileCache {
    ttl: Duration,
    max_entries: usize,
    entries: OnceLock<Mutex<HashMap<PathBuf, CachedEntry>>>,
    pass_salt: OnceLock<[u8; 32]>,
    #[cfg(test)]
    decrypts: OnceLock<Mutex<Vec<PathBuf>>>,
}

impl SecretFileCache {
    pub(crate) const fn new(ttl: Duration, max_entries: usize) -> Self {
        Self {
            ttl,
            max_entries,
            entries: OnceLock::new(),
            pass_salt: OnceLock::new(),
            #[cfg(test)]
            decrypts: OnceLock::new(),
        }
    }

    fn map(&self) -> &Mutex<HashMap<PathBuf, CachedEntry>> {
        self.entries.get_or_init(|| Mutex::new(HashMap::new()))
    }

    fn passphrase_fingerprint(&self, passphrase: &str) -> [u8; 32] {
        let salt = self.pass_salt.get_or_init(|| {
            let mut buf = [0u8; 32];
            rand::rngs::OsRng.fill_bytes(&mut buf);
            buf
        });
        let mut hasher = Sha256::new();
        hasher.update(salt);
        hasher.update(passphrase.as_bytes());
        hasher.finalize().into()
    }

    #[cfg(test)]
    fn note_decrypt(&self, path: &Path) {
        let log = self.decrypts.get_or_init(|| Mutex::new(Vec::new()));
        if let Ok(mut guard) = log.lock() {
            guard.push(path.to_path_buf());
        }
    }

    #[cfg(test)]
    pub(crate) fn decrypts_of(&self, path: &Path) -> usize {
        let Some(log) = self.decrypts.get() else {
            return 0;
        };
        log.lock()
            .map(|guard| guard.iter().filter(|p| p.as_path() == path).count())
            .unwrap_or(0)
    }

    fn read_key_and_blob(&self, path: &Path, passphrase: &str) -> Result<(CacheKey, Vec<u8>)> {
        let meta = std::fs::metadata(path)
            .with_context(|| format!("stat secret file '{}'", path.display()))?;
        let blob = std::fs::read(path)
            .with_context(|| format!("read secret file '{}'", path.display()))?;
        let blob_sha256: [u8; 32] = Sha256::digest(&blob).into();
        let key = CacheKey {
            path: path.to_path_buf(),
            mtime: meta.modified().ok(),
            len: meta.len(),
            blob_sha256,
            pass_fp: self.passphrase_fingerprint(passphrase),
        };
        Ok((key, blob))
    }

    fn lookup(&self, key: &CacheKey, now: Instant, ttl: Duration) -> Option<Zeroizing<Vec<u8>>> {
        let mut map = self.map().lock().ok()?;
        match map.get_mut(&key.path) {
            Some(entry)
                if entry.key == *key && now.saturating_duration_since(entry.last_used) <= ttl =>
            {
                entry.last_used = now;
                Some(entry.plaintext.clone())
            }
            Some(_) => {
                // File changed, passphrase differed, or idle TTL elapsed: evict and zeroize now.
                map.remove(&key.path);
                None
            }
            None => None,
        }
    }

    fn store(&self, key: CacheKey, plaintext: Zeroizing<Vec<u8>>, now: Instant, ttl: Duration) {
        if let Ok(mut map) = self.map().lock() {
            map.retain(|_, entry| now.saturating_duration_since(entry.last_used) <= ttl);
            if map.len() >= self.max_entries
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
                CachedEntry {
                    key,
                    plaintext,
                    last_used: now,
                },
            );
        }
    }

    /// Decrypt `path` with `passphrase`, serving warm hits from memory.
    pub(crate) fn load_or_decrypt<F>(
        &self,
        path: &Path,
        passphrase: &str,
        decrypt_context: F,
    ) -> Result<Zeroizing<Vec<u8>>>
    where
        F: FnOnce() -> String,
    {
        self.load_or_decrypt_at(path, passphrase, Instant::now(), self.ttl, decrypt_context)
    }

    pub(crate) fn load_or_decrypt_at<F>(
        &self,
        path: &Path,
        passphrase: &str,
        now: Instant,
        ttl: Duration,
        decrypt_context: F,
    ) -> Result<Zeroizing<Vec<u8>>>
    where
        F: FnOnce() -> String,
    {
        let (key, blob) = self.read_key_and_blob(path, passphrase)?;
        if let Some(plaintext) = self.lookup(&key, now, ttl) {
            return Ok(plaintext);
        }
        #[cfg(test)]
        self.note_decrypt(path);
        let plaintext =
            Zeroizing::new(crypto::decrypt_data(&blob, passphrase).with_context(decrypt_context)?);
        self.store(key, plaintext.clone(), now, ttl);
        Ok(plaintext)
    }

    /// Remove and zeroize a single cached path.
    pub(crate) fn invalidate_path(&self, path: &Path) {
        if let Ok(mut map) = self.map().lock() {
            map.remove(path);
        }
    }

    /// Remove and zeroize all cached paths located under `dir`.
    pub(crate) fn invalidate_dir(&self, dir: &Path) {
        if let Ok(mut map) = self.map().lock() {
            map.retain(|path, _| !path.starts_with(dir));
        }
    }

    #[cfg(test)]
    pub(crate) fn clear(&self) {
        if let Ok(mut map) = self.map().lock() {
            map.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_file_cache_hit_and_invalidation_paths() {
        let cache = SecretFileCache::new(SECRET_CACHE_TTL, 4);
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("cred.enc");
        let enc = crypto::encrypt_data(b"top-secret-json", "pass-1").unwrap();
        std::fs::write(&path, &enc).unwrap();

        let t0 = Instant::now();
        let first = cache
            .load_or_decrypt_at(&path, "pass-1", t0, SECRET_CACHE_TTL, || "decrypt".into())
            .unwrap();
        assert_eq!(first.as_slice(), b"top-secret-json");
        assert_eq!(cache.decrypts_of(&path), 1);

        // Warm hit does not run Argon2id again.
        let second = cache
            .load_or_decrypt_at(
                &path,
                "pass-1",
                t0 + Duration::from_secs(30),
                SECRET_CACHE_TTL,
                || "decrypt".into(),
            )
            .unwrap();
        assert_eq!(second.as_slice(), b"top-secret-json");
        assert_eq!(cache.decrypts_of(&path), 1);

        // Wrong passphrase evicts entry and fails decrypt.
        assert!(
            cache
                .load_or_decrypt_at(
                    &path,
                    "wrong-pass",
                    t0 + Duration::from_secs(31),
                    SECRET_CACHE_TTL,
                    || "decrypt".into(),
                )
                .is_err()
        );
        assert_eq!(cache.decrypts_of(&path), 2);

        // Repopulate then expire via idle TTL.
        let _ = cache
            .load_or_decrypt_at(
                &path,
                "pass-1",
                t0 + Duration::from_secs(32),
                SECRET_CACHE_TTL,
                || "decrypt".into(),
            )
            .unwrap();
        assert_eq!(cache.decrypts_of(&path), 3);

        let expired = t0 + Duration::from_secs(32) + SECRET_CACHE_TTL + Duration::from_secs(1);
        let _ = cache
            .load_or_decrypt_at(&path, "pass-1", expired, SECRET_CACHE_TTL, || {
                "decrypt".into()
            })
            .unwrap();
        assert_eq!(cache.decrypts_of(&path), 4);

        // Explicit dir invalidation forces re-decryption.
        cache.invalidate_dir(tmp.path());
        let _ = cache
            .load_or_decrypt_at(&path, "pass-1", expired, SECRET_CACHE_TTL, || {
                "decrypt".into()
            })
            .unwrap();
        assert_eq!(cache.decrypts_of(&path), 5);

        // Replacing encrypted bytes on disk invalidates immediately.
        let enc2 = crypto::encrypt_data(b"updated-secret", "pass-2").unwrap();
        std::fs::write(&path, &enc2).unwrap();
        assert!(
            cache
                .load_or_decrypt_at(&path, "pass-1", expired, SECRET_CACHE_TTL, || {
                    "decrypt".into()
                })
                .is_err()
        );
        let updated = cache
            .load_or_decrypt_at(&path, "pass-2", expired, SECRET_CACHE_TTL, || {
                "decrypt".into()
            })
            .unwrap();
        assert_eq!(updated.as_slice(), b"updated-secret");

        // Explicit cache clear forces re-decryption.
        let before_clear = cache.decrypts_of(&path);
        cache.clear();
        let _ = cache
            .load_or_decrypt_at(&path, "pass-2", expired, SECRET_CACHE_TTL, || {
                "decrypt".into()
            })
            .unwrap();
        assert_eq!(cache.decrypts_of(&path), before_clear + 1);
    }
}
