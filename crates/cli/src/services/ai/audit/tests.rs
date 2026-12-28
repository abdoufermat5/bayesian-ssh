use super::*;
use std::sync::Arc;

pub(crate) fn cfg(dir: &Path) -> AppConfig {
    AppConfig {
        database_path: dir.join("env").join("bssh.db"),
        ..Default::default()
    }
}

fn started(n: usize) -> AiEvent {
    AiEvent::RunStarted {
        run_id: format!("run-{n}"),
        client: "test".into(),
        on_behalf_of: "alice".into(),
        policy: "default".into(),
        policy_hash: "h".into(),
    }
}

#[test]
fn append_and_verify_chain() {
    let d = tempfile::tempdir().unwrap();
    let c = cfg(d.path());
    let a = LocalAudit::open(&c).unwrap();
    for i in 0..5 {
        a.record(&started(i)).unwrap();
    }
    let r = verify(&c).unwrap();
    assert!(r.ok, "{r:?}");
    assert_eq!(r.entries, 5);
    assert_eq!(read_entries(&c).unwrap().len(), 5);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let m = |p: PathBuf| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(m(events_path(&c)), 0o600);
        assert_eq!(m(audit_dir(&c).join("device.key")), 0o600);
    }
}

#[test]
fn empty_log_verifies() {
    let d = tempfile::tempdir().unwrap();
    let r = verify(&cfg(d.path())).unwrap();
    assert!(r.ok && r.entries == 0);
}

#[test]
fn tamper_is_detected() {
    let d = tempfile::tempdir().unwrap();
    let c = cfg(d.path());
    let a = LocalAudit::open(&c).unwrap();
    for i in 0..3 {
        a.record(&started(i)).unwrap();
    }
    let p = events_path(&c);
    let text = std::fs::read_to_string(&p).unwrap();
    // Modify an event.
    std::fs::write(&p, text.replace("run-1", "run-X")).unwrap();
    let r = verify(&c).unwrap();
    assert!(!r.ok);
    assert_eq!(r.first_bad, Some(2));
    // Delete the middle line: gap.
    let lines: Vec<&str> = text.lines().collect();
    std::fs::write(&p, format!("{}\n{}\n", lines[0], lines[2])).unwrap();
    let r = verify(&c).unwrap();
    assert!(!r.ok);
    assert_eq!(r.first_bad, Some(3));
    // Restore, then forge a signature.
    std::fs::write(&p, &text).unwrap();
    assert!(verify(&c).unwrap().ok);
    let mut raw: Vec<RawEntry> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    raw[2].sig = "00".repeat(64);
    let forged: String = raw
        .iter()
        .map(|e| serde_json::to_string(e).unwrap() + "\n")
        .collect();
    std::fs::write(&p, forged).unwrap();
    let r = verify(&c).unwrap();
    assert!(!r.ok);
    assert_eq!(r.error.as_deref(), Some("bad signature"));
}

#[test]
fn concurrent_appends_keep_chain() {
    let d = tempfile::tempdir().unwrap();
    let c = Arc::new(cfg(d.path()));
    let mut hs = Vec::new();
    for t in 0..4 {
        let c = c.clone();
        hs.push(std::thread::spawn(move || {
            // Separate handles, like separate processes.
            let a = LocalAudit::open(&c).unwrap();
            for i in 0..10 {
                a.record(&started(t * 100 + i)).unwrap();
            }
        }));
    }
    for h in hs {
        h.join().unwrap();
    }
    let r = verify(&c).unwrap();
    assert!(r.ok, "{r:?}");
    assert_eq!(r.entries, 40);
}
