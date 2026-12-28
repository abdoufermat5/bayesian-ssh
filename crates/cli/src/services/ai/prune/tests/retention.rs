use super::*;

#[test]
fn stubs_verify_and_leave_kept_runs_unchanged() {
    let d = tempfile::tempdir().unwrap();
    let c = cfg(d.path());
    let a = LocalAudit::open(&c).unwrap();
    for id in ["run-a", "run-b", "run-c"] {
        add_run(&c, &a, id, true);
    }
    let before_a = report::run_report(&c, "run-a").unwrap().to_json().unwrap();
    let before_c = report::run_report(&c, "run-c").unwrap().to_json().unwrap();

    let out = execute(&c, &runs_req(&["run-b"])).unwrap();
    assert!(out.verify_ok);
    assert_eq!(out.plan.entries, 4);

    let v = audit::verify(&c).unwrap();
    assert!(v.ok, "{v:?}");
    let raw = raw_lines(&c);
    assert_eq!(raw.len(), 12, "a stub replaces each entry, none is dropped");
    let stubs: Vec<_> = raw.iter().filter(|e| e.pruned).collect();
    assert_eq!(stubs.len(), 4);
    assert!(stubs.iter().all(|e| e.event.is_null()));
    assert_eq!(
        audit::read_entries(&c).unwrap().len(),
        8,
        "stubs are skipped"
    );
    assert!(!audit::anchor_path(&c).exists(), "b is in the middle");
    assert_eq!(
        report::run_report(&c, "run-a").unwrap().to_json().unwrap(),
        before_a
    );
    assert_eq!(
        report::run_report(&c, "run-c").unwrap().to_json().unwrap(),
        before_c
    );
    assert!(report::run_report(&c, "run-b").map_or(true, |r| r.calls.is_empty()));
    // Its recordings are gone, the others' stay.
    assert!(report::run_casts(&c, "run-b").is_empty());
    assert_eq!(report::run_casts(&c, "run-a").len(), 2);
}

#[test]
fn leading_stubs_fold_into_the_anchor_and_append_continues() {
    let (_d, c, a) = three_runs();
    execute(&c, &runs_req(&["run-a"])).unwrap();
    let anchor: audit::Anchor =
        serde_json::from_str(&std::fs::read_to_string(audit::anchor_path(&c)).unwrap()).unwrap();
    assert_eq!(anchor.seq, 4);
    assert_eq!(raw_lines(&c)[0].seq, 5);
    assert!(audit::verify(&c).unwrap().ok);

    a.append(&started("run-d")).unwrap();
    assert_eq!(*seqs(&c).last().unwrap(), 13);
    assert!(audit::verify(&c).unwrap().ok);

    // Prune the rest of the ended runs: the file empties, the anchor moves to the end.
    let out = execute(&c, &req(PruneSelection::All, PruneMode::Delete)).unwrap();
    assert!(out.verify_ok);
    assert_eq!(out.plan.skipped_active, vec!["run-d".to_string()]);
    assert_eq!(raw_lines(&c).len(), 1, "only the live run's entry is left");
    a.append(&call("run-d", 0)).unwrap();
    assert_eq!(*seqs(&c).last().unwrap(), 14);
    let v = audit::verify(&c).unwrap();
    assert!(v.ok, "{v:?}");

    // Everything gone but a stub-free tail: empty log + anchor still appends.
    std::fs::write(audit::events_path(&c), "").unwrap();
    let a2 = LocalAudit::open(&c).unwrap();
    let seq = a2.append(&started("run-e")).unwrap();
    assert!(seq > 1, "continues after the anchor, got {seq}");
    assert!(audit::verify(&c).unwrap().ok);
}

#[test]
fn append_after_everything_is_dropped() {
    let d = tempfile::tempdir().unwrap();
    let c = cfg(d.path());
    let a = LocalAudit::open(&c).unwrap();
    add_run(&c, &a, "run-a", true);
    execute(&c, &req(PruneSelection::All, PruneMode::Delete)).unwrap();
    assert_eq!(std::fs::read_to_string(audit::events_path(&c)).unwrap(), "");
    assert!(audit::verify(&c).unwrap().ok);
    let seq = a.append(&started("run-b")).unwrap();
    assert_eq!(seq, 5);
    assert!(audit::verify(&c).unwrap().ok);
}

#[test]
fn wipe_resets_the_chain_and_removes_everything() {
    let d = tempfile::tempdir().unwrap();
    let c = cfg(d.path());
    let a = LocalAudit::open(&c).unwrap();
    add_run(&c, &a, "run-a", true);
    add_run(&c, &a, "run-b", true);
    add_backup(&c, "run-a");
    let store = AiStore::open(&c).unwrap();
    store
        .start_run(&RunRecord {
            id: "run-a".into(),
            client: "x".into(),
            on_behalf_of: "alice".into(),
            policy: "default".into(),
            started: Utc::now().to_rfc3339(),
            ended: None,
            reason: None,
        })
        .unwrap();
    store.end_run("run-a", "done").unwrap();
    execute(&c, &runs_req(&["run-a"])).unwrap();
    assert!(audit::anchor_path(&c).exists());
    let key = std::fs::read(audit::audit_dir(&c).join("device.key")).unwrap();

    let out = execute(&c, &req(PruneSelection::All, PruneMode::Wipe)).unwrap();
    assert!(out.verify_ok);
    assert!(!audit::events_path(&c).exists() && !audit::anchor_path(&c).exists());
    assert_eq!(
        std::fs::read(audit::audit_dir(&c).join("device.key")).unwrap(),
        key
    );
    assert!(!ai_dir(&c).join("backups").exists());
    assert!(all_casts(&c).is_empty());
    assert!(store.list_runs(false, 10).unwrap().is_empty());

    assert_eq!(a.append(&started("run-n")).unwrap(), 1, "back to genesis");
    assert!(audit::verify(&c).unwrap().ok);
}

#[test]
fn wipe_needs_all_and_no_active_runs() {
    let d = tempfile::tempdir().unwrap();
    let c = cfg(d.path());
    let a = LocalAudit::open(&c).unwrap();
    add_run(&c, &a, "run-a", true);
    add_run(&c, &a, "run-live", false);
    assert!(
        execute(
            &c,
            &req(PruneSelection::OlderThan { days: 0 }, PruneMode::Wipe)
        )
        .is_err()
    );
    let before = std::fs::read(audit::events_path(&c)).unwrap();
    let wipe = req(PruneSelection::All, PruneMode::Wipe);
    assert_eq!(plan(&c, &wipe).unwrap().skipped_active, vec!["run-live"]);
    let err = execute(&c, &wipe).unwrap_err();
    assert!(err.to_string().contains("active"), "{err}");
    assert_eq!(std::fs::read(audit::events_path(&c)).unwrap(), before);
    assert_eq!(report::run_casts(&c, "run-a").len(), 2);
}

#[test]
fn stub_tampering_is_detected() {
    let (_d, c, _a) = mid_stub_fixture();
    let path = audit::events_path(&c);
    let good = std::fs::read_to_string(&path).unwrap();
    let stub_idx = raw_lines(&c).iter().position(|e| e.pruned).unwrap();
    let mutate = |f: &dyn Fn(&mut audit::RawEntry)| {
        let mut raw = raw_lines(&c);
        f(&mut raw[stub_idx]);
        let text: String = raw
            .iter()
            .map(|e| serde_json::to_string(e).unwrap() + "\n")
            .collect();
        std::fs::write(&path, text).unwrap();
        let v = audit::verify(&c).unwrap();
        std::fs::write(&path, &good).unwrap();
        v
    };
    assert!(audit::verify(&c).unwrap().ok);
    let v = mutate(&|e| e.hash = "ab".repeat(32));
    assert!(!v.ok, "{v:?}");
    let v = mutate(&|e| e.sig = "00".repeat(64));
    assert_eq!(v.error.as_deref(), Some("bad signature"));
    let v = mutate(&|e| e.prev_hash = "cd".repeat(32));
    assert!(!v.ok, "{v:?}");
    let v = mutate(&|e| e.seq += 100);
    assert!(!v.ok, "{v:?}");
    let v = mutate(&|e| e.event = serde_json::json!({"smuggled": true}));
    assert!(!v.ok, "{v:?}");
    // The untouched log still verifies.
    assert!(audit::verify(&c).unwrap().ok);
}

#[test]
fn anchor_forgery_is_detected() {
    let (_d, c, _a) = three_runs();
    execute(&c, &runs_req(&["run-a"])).unwrap();
    let path = audit::anchor_path(&c);
    let good = std::fs::read_to_string(&path).unwrap();
    assert!(audit::verify(&c).unwrap().ok);
    let edit = |f: &dyn Fn(&mut audit::Anchor)| {
        let mut a: audit::Anchor = serde_json::from_str(&good).unwrap();
        f(&mut a);
        std::fs::write(&path, serde_json::to_string(&a).unwrap()).unwrap();
        let v = audit::verify(&c).unwrap();
        std::fs::write(&path, &good).unwrap();
        v
    };
    assert!(!edit(&|a| a.hash = "ef".repeat(32)).ok);
    assert!(!edit(&|a| a.seq += 1).ok);
    assert!(!edit(&|a| a.sig = "00".repeat(64)).ok);
    // Removing the anchor leaves a log that no longer starts at genesis.
    std::fs::remove_file(&path).unwrap();
    assert!(!audit::verify(&c).unwrap().ok);
    std::fs::write(&path, &good).unwrap();
    assert!(audit::verify(&c).unwrap().ok);
}

#[test]
fn archive_keeps_hash_matched_lines_and_copies() {
    let (d, c, _a) = three_runs();
    add_backup(&c, "run-a");
    let before: HashMap<u64, String> = audit::read_entries(&c)
        .unwrap()
        .into_iter()
        .map(|e| (e.seq, e.hash))
        .collect();
    let dest = d.path().join("out").join("arch");
    let mut r = runs_req(&["run-a", "run-b"]);
    r.mode = PruneMode::Archive;
    r.archive_dir = Some(dest.clone());
    let out = execute(&c, &r).unwrap();
    assert!(out.verify_ok);
    assert_eq!(out.archive_dir.as_deref(), Some(dest.as_path()));

    let archived: Vec<audit::RawEntry> = std::fs::read_to_string(dest.join("events.jsonl"))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(archived.len(), 8);
    for e in &archived {
        assert_eq!(before[&e.seq], e.hash, "archived hash matches the original");
        assert!(!e.event.is_null());
    }
    // The anchor stands for the last archived entry of the leading run of stubs.
    let anchor: audit::Anchor =
        serde_json::from_str(&std::fs::read_to_string(audit::anchor_path(&c)).unwrap()).unwrap();
    assert_eq!(anchor.hash, archived.last().unwrap().hash);
    assert_eq!(anchor.seq, 8);

    assert_eq!(
        std::fs::read_dir(dest.join("recordings")).unwrap().count(),
        4
    );
    assert_eq!(
        std::fs::read(dest.join("backups/run-a/change-1/s1.orig")).unwrap(),
        b"original"
    );
    let manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dest.join("manifest.json")).unwrap())
            .unwrap();
    assert_eq!(manifest["runs"].as_array().unwrap().len(), 2);
    assert_eq!(manifest["entries"], 8);
    assert_eq!(manifest["bssh_version"], env!("CARGO_PKG_VERSION"));
    // Originals are gone.
    assert!(!ai_dir(&c).join("backups/run-a").exists());
    assert!(report::run_casts(&c, "run-a").is_empty());
    // An archive is never overwritten.
    let mut again = runs_req(&["run-c"]);
    again.mode = PruneMode::Archive;
    again.archive_dir = Some(dest);
    assert!(execute(&c, &again).is_err());
    assert_eq!(
        report::run_casts(&c, "run-c").len(),
        2,
        "failed archive deletes nothing"
    );
    // And not inside what gets deleted.
    again.archive_dir = Some(recordings_dir(&c).join("arch"));
    assert!(execute(&c, &again).is_err());
}

#[test]
fn default_archive_goes_under_ai_dir() {
    let (_d, c, _a) = three_runs();
    let mut r = runs_req(&["run-a"]);
    r.mode = PruneMode::Archive;
    let p = plan(&c, &r).unwrap();
    assert!(
        p.archive_dir
            .unwrap()
            .starts_with(ai_dir(&c).join("archive"))
    );
    let out = execute(&c, &r).unwrap();
    let dir = out.archive_dir.unwrap();
    assert!(dir.starts_with(ai_dir(&c).join("archive")) && dir.join("manifest.json").exists());
    assert!(storage(&c).unwrap().archives_bytes > 0);
}

#[test]
fn active_runs_are_never_pruned() {
    let d = tempfile::tempdir().unwrap();
    let c = cfg(d.path());
    let a = LocalAudit::open(&c).unwrap();
    add_run(&c, &a, "run-old", true);
    add_run(&c, &a, "run-live", false);
    add_backup(&c, "run-live");

    for sel in [
        PruneSelection::All,
        PruneSelection::OlderThan { days: 0 },
        PruneSelection::Runs {
            ids: vec!["run-live".into()],
        },
    ] {
        let out = execute(&c, &req(sel, PruneMode::Delete)).unwrap();
        assert!(out.verify_ok);
        assert!(
            out.plan.runs.iter().all(|r| r.run_id != "run-live"),
            "{:?}",
            out.plan
        );
    }
    assert!(plan(&c, &runs_req(&["run-live"])).unwrap().skipped_active == vec!["run-live"]);
    assert_eq!(report::run_casts(&c, "run-live").len(), 2);
    assert!(ai_dir(&c).join("backups/run-live").exists());
    let live: Vec<_> = audit::read_entries(&c).unwrap();
    assert_eq!(live.len(), 3, "start and two calls of the live run");
}
