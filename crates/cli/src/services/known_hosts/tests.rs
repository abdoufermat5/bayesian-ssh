use super::*;
use tempfile::NamedTempFile;

fn dummy_key(seed: u8) -> Vec<u8> {
    vec![seed; 32]
}

#[test]
fn append_and_find_plain_entry() {
    let f = NamedTempFile::new().unwrap();
    let key = dummy_key(0xAB);
    append(f.path(), "example.com", 22, "ssh-ed25519", &key).unwrap();
    let result = check(f.path(), "example.com", 22, "ssh-ed25519", &key).unwrap();
    assert_eq!(result, CheckResult::KnownGood);
}

#[test]
fn unknown_host_returns_unknown() {
    let f = NamedTempFile::new().unwrap();
    let key = dummy_key(0x01);
    let result = check(f.path(), "nowhere.example", 22, "ssh-ed25519", &key).unwrap();
    assert_eq!(result, CheckResult::Unknown);
}

#[test]
fn mismatch_detected() {
    let f = NamedTempFile::new().unwrap();
    let stored = dummy_key(0x01);
    let remote = dummy_key(0x02);
    append(f.path(), "host.example", 22, "ssh-ed25519", &stored).unwrap();
    let result = check(f.path(), "host.example", 22, "ssh-ed25519", &remote).unwrap();
    assert!(matches!(result, CheckResult::Mismatch { .. }));
}

#[test]
fn non_standard_port_canonical_form() {
    let f = NamedTempFile::new().unwrap();
    let key = dummy_key(0x42);
    append(f.path(), "srv.example", 2222, "ssh-ed25519", &key).unwrap();
    // Standard port should NOT find the entry stored under port 2222
    let r1 = check(f.path(), "srv.example", 22, "ssh-ed25519", &key).unwrap();
    assert_eq!(r1, CheckResult::Unknown);
    // Correct port should match
    let r2 = check(f.path(), "srv.example", 2222, "ssh-ed25519", &key).unwrap();
    assert_eq!(r2, CheckResult::KnownGood);
}

#[test]
fn glob_star_matches_subdomain() {
    assert!(glob_match("*.example.com", "foo.example.com"));
    assert!(!glob_match("*.example.com", "example.com"));
}

#[test]
fn fingerprint_format() {
    let key = dummy_key(0xFF);
    let fp = fingerprint_sha256(&key);
    assert!(fp.starts_with("SHA256:"));
    assert!(!fp.ends_with('='));
}

#[test]
fn revoked_key_is_reported_even_after_good_entry() {
    let f = NamedTempFile::new().unwrap();
    let key = dummy_key(0x07);
    append(f.path(), "rev.example", 22, "ssh-ed25519", &key).unwrap();
    let mut file = fs::OpenOptions::new().append(true).open(f.path()).unwrap();
    writeln!(file, "@revoked * ssh-ed25519 {}", B64.encode(&key)).unwrap();
    let r = check(f.path(), "rev.example", 22, "ssh-ed25519", &key).unwrap();
    assert!(matches!(r, CheckResult::Revoked { .. }));
}

#[test]
fn any_matching_entry_wins_over_stale_one() {
    let f = NamedTempFile::new().unwrap();
    append(f.path(), "rot.example", 22, "ssh-ed25519", &dummy_key(0x01)).unwrap();
    append(f.path(), "rot.example", 22, "ssh-ed25519", &dummy_key(0x02)).unwrap();
    let r = check(f.path(), "rot.example", 22, "ssh-ed25519", &dummy_key(0x02)).unwrap();
    assert_eq!(r, CheckResult::KnownGood);
}

#[test]
fn cert_authority_line_is_not_a_host_key() {
    let f = NamedTempFile::new().unwrap();
    let mut file = fs::OpenOptions::new().append(true).open(f.path()).unwrap();
    writeln!(
        file,
        "@cert-authority ca.example ssh-ed25519 {}",
        B64.encode(dummy_key(9))
    )
    .unwrap();
    let r = check(f.path(), "ca.example", 22, "ssh-ed25519", &dummy_key(1)).unwrap();
    assert_eq!(r, CheckResult::Unknown);
}

#[test]
fn default_port_entry_does_not_match_other_port() {
    let f = NamedTempFile::new().unwrap();
    append(f.path(), "multi.example", 22, "ssh-ed25519", &dummy_key(1)).unwrap();
    let r = check(
        f.path(),
        "multi.example",
        2222,
        "ssh-ed25519",
        &dummy_key(2),
    )
    .unwrap();
    assert_eq!(r, CheckResult::Unknown);
}

#[test]
fn blob_key_type_reads_wire_name() {
    let mut blob = Vec::new();
    blob.extend_from_slice(&7u32.to_be_bytes());
    blob.extend_from_slice(b"ssh-rsa");
    blob.extend_from_slice(&[0, 0, 0, 1, 0x23]);
    assert_eq!(blob_key_type(&blob), Some("ssh-rsa"));
    assert_eq!(blob_key_type(&[0, 0, 0, 9, b'x']), None);
    assert_eq!(blob_key_type(&[0xff, 0xff, 0xff, 0xff]), None);
    assert_eq!(blob_key_type(&[]), None);
}

#[test]
fn cache_hits_on_unchanged_file_and_invalidates_on_update() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("known_hosts");
    let key1 = dummy_key(0x11);
    let key2 = dummy_key(0x22);
    let key3 = dummy_key(0x33);

    append(&path, "first.example", 22, "ssh-ed25519", &key1).unwrap();

    // First load populates the cache (miss); second load hits the cache.
    let loaded1 = load_entries_with_hit(&path).unwrap().unwrap();
    assert!(!loaded1.cache_hit);
    assert_eq!(loaded1.entries.len(), 1);
    let loaded2 = load_entries_with_hit(&path).unwrap().unwrap();
    assert!(loaded2.cache_hit);
    assert!(Arc::ptr_eq(&loaded1.entries, &loaded2.entries));
    assert_eq!(
        check(&path, "first.example", 22, "ssh-ed25519", &key1).unwrap(),
        CheckResult::KnownGood
    );

    // `append()` invalidates the cache so the new entry is observed immediately.
    append(&path, "second.example", 22, "ssh-ed25519", &key2).unwrap();
    let loaded3 = load_entries_with_hit(&path).unwrap().unwrap();
    assert!(!loaded3.cache_hit);
    assert_eq!(loaded3.entries.len(), 2);
    assert_eq!(
        check(&path, "second.example", 22, "ssh-ed25519", &key2).unwrap(),
        CheckResult::KnownGood
    );
    // Subsequent read is a cache hit again.
    let loaded4 = load_entries_with_hit(&path).unwrap().unwrap();
    assert!(loaded4.cache_hit);

    // External file update (bypassing `append`) changes size/mtime and invalidates cache.
    {
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(file, "third.example ssh-ed25519 {}", B64.encode(&key3)).unwrap();
    }
    let loaded5 = load_entries_with_hit(&path).unwrap().unwrap();
    assert!(!loaded5.cache_hit);
    assert_eq!(loaded5.entries.len(), 3);
    assert_eq!(
        check(&path, "third.example", 22, "ssh-ed25519", &key3).unwrap(),
        CheckResult::KnownGood
    );

    // Deleting the file never serves stale cached entries.
    fs::remove_file(&path).unwrap();
    assert_eq!(
        check(&path, "first.example", 22, "ssh-ed25519", &key1).unwrap(),
        CheckResult::Unknown
    );
}
