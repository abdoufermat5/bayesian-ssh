use super::*;

fn entry_hash(seq: u64, ts: &str, event: &serde_json::Value, prev_hash: &str) -> String {
    let canon = format!("{seq}\n{ts}\n{event}\n{prev_hash}");
    hex(&Sha256::digest(canon.as_bytes()))
}

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Result<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.is_ascii() {
        anyhow::bail!("bad hex");
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|e| anyhow::anyhow!("bad hex: {e}")))
        .collect()
}

/// Load the audit key, creating it (0600) on first use. Called with the log lock held.
fn load_or_create_key(dir: &Path) -> Result<SigningKey> {
    let kp = key_path(dir);
    if kp.exists() {
        let text = std::fs::read_to_string(&kp).context("read audit key")?;
        let bytes = unhex(text.trim())?;
        let arr: [u8; 32] = bytes
            .try_into()
            .map_err(|_| anyhow::anyhow!("audit key has the wrong length"))?;
        return Ok(SigningKey::from_bytes(&arr));
    }
    let mut seed = [0u8; 32];
    rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut seed);
    let key = SigningKey::from_bytes(&seed);
    let mut f = open_private(&kp, WriteMode::Overwrite)?;
    f.write_all(hex(&seed).as_bytes())?;
    f.flush()?;
    let pp = pub_path(dir);
    std::fs::write(&pp, hex(key.verifying_key().as_bytes()))?;
    Ok(key)
}

pub(super) fn anchor_message(seq: u64, hash: &str) -> String {
    format!("anchor\n{seq}\n{hash}")
}

/// The signing key, which must already exist: pruning never invents a new one.
pub(super) fn load_key(dir: &Path) -> Result<SigningKey> {
    anyhow::ensure!(
        key_path(dir).exists(),
        "the audit key is missing, so the log cannot be re-anchored"
    );
    load_or_create_key(dir)
}

/// Append-only, hash-chained, Ed25519-signed JSONL log in `<ai_dir>/audit/`.
pub struct LocalAudit {
    config: AppConfig,
    dir: PathBuf,
    key: OnceLock<SigningKey>,
}

impl LocalAudit {
    pub fn open(config: &AppConfig) -> anyhow::Result<Self> {
        let dir = audit_dir(config);
        ensure_dir(dir.parent().unwrap_or(&dir))?;
        ensure_dir(&dir)?;
        Ok(Self {
            config: config.clone(),
            dir,
            key: OnceLock::new(),
        })
    }

    /// Append one event; returns the new entry's sequence number.
    pub fn append(&self, event: &AiEvent) -> Result<u64> {
        let value = serde_json::to_value(event)?;
        // Several `bssh ai mcp` processes share the file: hold the lock for the whole append.
        // A prune may have replaced the file while we waited; `lock_log` reopens it then.
        let mut f = lock_log(&self.dir.join("events.jsonl"), LockKind::Exclusive)?
            .context("audit log vanished while locking")?;
        let res = self.append_locked(&mut f, value);
        let _ = f.unlock();
        res
    }

    fn append_locked(&self, f: &mut std::fs::File, event: serde_json::Value) -> Result<u64> {
        let key = match self.key.get() {
            Some(k) => k,
            None => {
                let k = load_or_create_key(&self.dir)?;
                let _ = self.key.set(k);
                self.key.get().expect("signing key initialized")
            }
        };
        let (seq, prev_hash) = match last_line(f)? {
            Some(line) => {
                let last: RawEntry =
                    serde_json::from_str(&line).context("last audit line is not valid")?;
                (last.seq + 1, last.hash)
            }
            // Empty log: continue after the anchor of a pruned one, else start the chain.
            None => match read_anchor(&self.dir)? {
                Some(a) => (a.seq + 1, a.hash),
                None => (1, GENESIS_HASH.to_string()),
            },
        };
        let ts = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let hash = entry_hash(seq, &ts, &event, &prev_hash);
        let sig = hex(&key.sign(hash.as_bytes()).to_bytes());
        let entry = RawEntry {
            seq,
            ts,
            event,
            prev_hash,
            hash,
            sig,
            pruned: false,
        };
        let mut line = serde_json::to_string(&entry)?;
        line.push('\n');
        f.write_all(line.as_bytes())?;
        f.flush()?;
        Ok(seq)
    }
}

impl AuditSink for LocalAudit {
    fn record(&self, event: &AiEvent) -> anyhow::Result<()> {
        self.append(event)?;
        // Local append is the source of truth; a forwarding failure must not lose the event.
        if let Err(e) = super::super::teams::forward_event(&self.config, event) {
            tracing::warn!("forwarding AI audit event to Teams failed: {e}");
        }
        Ok(())
    }
}

fn bad(entries: u64, seq: u64, msg: &str) -> VerifyReport {
    VerifyReport {
        entries,
        ok: false,
        first_bad: Some(seq),
        error: Some(msg.to_string()),
    }
}

fn sig_ok(vk: &VerifyingKey, msg: &str, sig: &str) -> bool {
    unhex(sig)
        .ok()
        .and_then(|b| <[u8; 64]>::try_from(b).ok())
        .map(|b| {
            vk.verify(msg.as_bytes(), &Signature::from_bytes(&b))
                .is_ok()
        })
        .unwrap_or(false)
}

fn verifying_key(dir: &Path) -> Result<VerifyingKey> {
    match std::fs::read_to_string(pub_path(dir)) {
        Ok(t) => {
            let arr: [u8; 32] = unhex(t.trim())?
                .try_into()
                .map_err(|_| anyhow::anyhow!("audit public key has the wrong length"))?;
            Ok(VerifyingKey::from_bytes(&arr)?)
        }
        Err(_) => {
            let t =
                std::fs::read_to_string(key_path(dir)).context("no audit key to verify with")?;
            let arr: [u8; 32] = unhex(t.trim())?
                .try_into()
                .map_err(|_| anyhow::anyhow!("audit key has the wrong length"))?;
            Ok(SigningKey::from_bytes(&arr).verifying_key())
        }
    }
}

/// Check sequence, hash chain and signatures of the whole log. The chain starts at the
/// anchor when there is one. A stub is checked for its position, its link to the previous
/// entry and its signature; its hash can't be recomputed because the event is gone.
pub fn verify(config: &AppConfig) -> Result<VerifyReport> {
    let dir = audit_dir(config);
    let (lines, anchor) = match snapshot(config) {
        Ok(s) => s,
        Err(e) => {
            return Ok(VerifyReport {
                entries: 0,
                ok: false,
                first_bad: None,
                error: Some(format!("{e:#}")),
            });
        }
    };
    let total = lines.len() as u64;
    if lines.is_empty() && anchor.is_none() {
        return Ok(VerifyReport {
            entries: 0,
            ok: true,
            first_bad: None,
            error: None,
        });
    }
    let vk = verifying_key(&dir)?;
    let (mut prev, mut want_seq) = match &anchor {
        Some(a) => {
            if !sig_ok(&vk, &anchor_message(a.seq, &a.hash), &a.sig) {
                return Ok(bad(total, a.seq, "bad anchor signature"));
            }
            (a.hash.clone(), a.seq + 1)
        }
        None => (GENESIS_HASH.to_string(), 1),
    };
    for l in &lines {
        let e = &l.entry;
        if let Some(a) = &anchor
            && e.seq <= a.seq
        {
            // Left over from a prune that stopped before rewriting the log: the anchor
            // already covers it, as long as it is the same chain.
            if e.seq == a.seq && e.hash != a.hash {
                return Ok(bad(total, e.seq, "entry does not match the anchor"));
            }
            continue;
        }
        if e.seq != want_seq {
            return Ok(bad(total, e.seq, "sequence gap or reorder"));
        }
        if e.prev_hash != prev {
            return Ok(bad(
                total,
                e.seq,
                "prev_hash does not match the previous entry",
            ));
        }
        if e.pruned {
            if !e.event.is_null() {
                return Ok(bad(total, e.seq, "pruned entry still carries an event"));
            }
        } else if entry_hash(e.seq, &e.ts, &e.event, &e.prev_hash) != e.hash {
            return Ok(bad(total, e.seq, "hash mismatch (entry was modified)"));
        }
        if !sig_ok(&vk, &e.hash, &e.sig) {
            return Ok(bad(total, e.seq, "bad signature"));
        }
        prev = e.hash.clone();
        want_seq += 1;
    }
    Ok(VerifyReport {
        entries: total,
        ok: true,
        first_bad: None,
        error: None,
    })
}
