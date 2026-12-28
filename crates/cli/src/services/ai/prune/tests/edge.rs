use super::*;

#[test]
fn what_decides_the_state_of_an_active_run() {
    let d = tempfile::tempdir().unwrap();
    let c = cfg(d.path());
    let a = LocalAudit::open(&c).unwrap();
    let now = Utc::now();
    add_run(&c, &a, "young", false);
    add_run(&c, &a, "ended-in-db", false);
    add_run(&c, &a, "done", true);
    let store = AiStore::open(&c).unwrap();
    let rec = |id: &str| RunRecord {
        id: id.into(),
        client: "x".into(),
        on_behalf_of: "a".into(),
        policy: "default".into(),
        started: now.to_rfc3339(),
        ended: None,
        reason: None,
    };
    store.start_run(&rec("ended-in-db")).unwrap();
    store.end_run("ended-in-db", "stopped").unwrap();
    store.start_run(&rec("young")).unwrap();

    let lines = audit::read_lines(&c).unwrap();
    let p = prepare(
        &c,
        &req(PruneSelection::All, PruneMode::Delete),
        &lines,
        now,
    )
    .unwrap();
    let mut got: Vec<_> = p.plan.runs.iter().map(|r| r.run_id.as_str()).collect();
    got.sort_unstable();
    assert_eq!(got, ["done", "ended-in-db"]);
    assert_eq!(p.plan.skipped_active, vec!["young"]);

    // A day and a bit later the run that never ended counts as abandoned.
    let later = now + Duration::hours(25);
    let lines = audit::read_lines(&c).unwrap();
    let p = prepare(
        &c,
        &req(PruneSelection::All, PruneMode::Delete),
        &lines,
        later,
    )
    .unwrap();
    assert!(
        p.plan.skipped_active.is_empty(),
        "{:?}",
        p.plan.skipped_active
    );
    assert_eq!(p.plan.runs.len(), 3);
}

#[cfg(unix)]
#[test]
fn a_live_socket_keeps_an_old_run_active() {
    let d = tempfile::tempdir().unwrap();
    let c = cfg(d.path());
    let a = LocalAudit::open(&c).unwrap();
    add_run(&c, &a, "run-live", false);
    add_run(&c, &a, "run-dead", false);
    let ai = ai_dir(&c);
    control_client::ensure_runs_dir(&ai).unwrap();
    let _listener =
        std::os::unix::net::UnixListener::bind(control_client::socket_path(&ai, "run-live"))
            .unwrap();
    // A socket nobody listens on is a crashed run.
    drop(
        std::os::unix::net::UnixListener::bind(control_client::socket_path(&ai, "run-dead"))
            .unwrap(),
    );
    let later = Utc::now() + Duration::days(40);
    let lines = audit::read_lines(&c).unwrap();
    let p = prepare(
        &c,
        &req(PruneSelection::All, PruneMode::Delete),
        &lines,
        later,
    )
    .unwrap();
    assert_eq!(p.plan.skipped_active, vec!["run-live"]);
    assert_eq!(p.plan.runs.len(), 1);
    assert_eq!(p.plan.runs[0].run_id, "run-dead");
}

#[test]
fn older_than_uses_the_end_time() {
    let (_d, c, _a) = three_runs();
    let now = Utc::now() + Duration::days(40);
    let lines = audit::read_lines(&c).unwrap();
    let older = |days| {
        prepare(
            &c,
            &req(PruneSelection::OlderThan { days }, PruneMode::Delete),
            &lines,
            now,
        )
        .unwrap()
        .plan
        .runs
        .len()
    };
    assert_eq!(older(30), 3);
    assert_eq!(older(60), 0);
}

#[test]
fn run_selection_takes_prefixes_and_rejects_the_unknown() {
    let (_d, c, _a) = three_runs();
    assert!(plan(&c, &runs_req(&["nope"])).is_err());
    assert!(
        plan(&c, &runs_req(&["run-"]))
            .unwrap_err()
            .to_string()
            .contains("ambiguous")
    );
    let p = plan(&c, &runs_req(&["run-b", "run-b", "run-"][..2])).unwrap();
    assert_eq!(p.runs.len(), 1);
    assert_eq!((p.entries, p.recordings), (4, 2));
    assert!(p.bytes > 0 && p.log_bytes_before > 0);
}

#[test]
fn plan_changes_nothing_and_what_narrows() {
    let (_d, c, _a) = three_runs();
    add_backup(&c, "run-a");
    let log = std::fs::read(audit::events_path(&c)).unwrap();
    let mut r = runs_req(&["run-a"]);
    r.what = PruneWhat {
        audit: false,
        recordings: false,
        backups: true,
        runs_db: false,
    };
    let p = plan(&c, &r).unwrap();
    assert_eq!((p.entries, p.recordings), (0, 0));
    assert_eq!(std::fs::read(audit::events_path(&c)).unwrap(), log);
    assert!(ai_dir(&c).join("backups/run-a").exists());

    execute(&c, &r).unwrap();
    assert!(!ai_dir(&c).join("backups/run-a").exists());
    assert_eq!(
        std::fs::read(audit::events_path(&c)).unwrap(),
        log,
        "log untouched"
    );
    assert_eq!(report::run_casts(&c, "run-a").len(), 2, "recordings kept");
}

#[test]
fn runs_db_rows_follow_the_run() {
    let (_d, c, _a) = three_runs();
    let store = AiStore::open(&c).unwrap();
    for id in ["run-a", "run-b"] {
        store
            .start_run(&RunRecord {
                id: id.into(),
                client: "x".into(),
                on_behalf_of: "a".into(),
                policy: "default".into(),
                started: Utc::now().to_rfc3339(),
                ended: None,
                reason: None,
            })
            .unwrap();
        store.end_run(id, "done").unwrap();
        store
            .note(id, crate::services::ai::store::CounterKind::Call)
            .unwrap();
    }
    let s = storage(&c).unwrap();
    assert_eq!(s.runs, 3);
    assert!(s.log_bytes > 0 && s.recordings_bytes > 0 && s.runs_db_bytes > 0);
    assert!(s.oldest.is_some());
    execute(&c, &runs_req(&["run-a"])).unwrap();
    assert!(store.run("run-a").unwrap().is_none());
    assert!(store.run("run-b").unwrap().is_some());
}

#[test]
fn a_run_id_that_extends_another_keeps_its_recordings() {
    let d = tempfile::tempdir().unwrap();
    let c = cfg(d.path());
    let a = LocalAudit::open(&c).unwrap();
    add_run(&c, &a, "run", true);
    add_run(&c, &a, "run-x", false);
    execute(&c, &runs_req(&["run"])).unwrap();
    assert_eq!(report::run_casts(&c, "run-x").len(), 2);
}

/// A writer that is waiting for the lock holds a handle on the old file. The prune replaces
/// the file, so the writer must notice and append to the new one.
#[test]
fn a_waiting_append_lands_in_the_new_file() {
    let (_d, c, a) = three_runs();
    let c = Arc::new(c);
    let mut log = LockedLog::lock(&c).unwrap();
    let writer = {
        let c = c.clone();
        std::thread::spawn(move || {
            let a = LocalAudit::open(&c).unwrap();
            a.append(&started("run-waiting")).unwrap()
        })
    };
    // Let it open the old file and block on the lock.
    std::thread::sleep(std::time::Duration::from_millis(300));
    let stub: HashSet<u64> = (1..=8).collect();
    let done = log.rewrite(&stub).unwrap();
    assert_eq!((done.stubbed, done.dropped), (8, 8));
    drop(log);
    let seq = writer.join().unwrap();
    assert_eq!(seq, 13);
    let v = audit::verify(&c).unwrap();
    assert!(v.ok, "{v:?}");
    assert!(
        seqs(&c).contains(&13),
        "the waiting append is in the log at the path"
    );
    drop(a);
}

#[test]
fn concurrent_appends_survive_repeated_prunes() {
    const PER_WRITER: usize = 40;
    let d = tempfile::tempdir().unwrap();
    let c = Arc::new(cfg(d.path()));
    LocalAudit::open(&c)
        .unwrap()
        .append(&started("live"))
        .unwrap();
    let writers: Vec<_> = (0..3)
        .map(|t| {
            let c = c.clone();
            std::thread::spawn(move || {
                let a = LocalAudit::open(&c).unwrap();
                for n in 0..PER_WRITER {
                    a.append(&call("live", t * 1000 + n)).unwrap();
                    std::thread::sleep(std::time::Duration::from_millis(3));
                }
            })
        })
        .collect();
    let a = LocalAudit::open(&c).unwrap();
    let mut round = 0;
    while round < 5 || writers.iter().any(|h| !h.is_finished()) {
        let id = format!("done-{round}");
        a.append(&started(&id)).unwrap();
        a.append(&ended(&id)).unwrap();
        let out = execute(&c, &req(PruneSelection::All, PruneMode::Delete)).unwrap();
        assert!(out.verify_ok, "round {round}");
        assert_eq!(out.plan.skipped_active, vec!["live"]);
        round += 1;
    }
    for h in writers {
        h.join().unwrap();
    }
    let v = audit::verify(&c).unwrap();
    assert!(v.ok, "{v:?}");
    let live = audit::read_entries(&c)
        .unwrap()
        .into_iter()
        .filter(|e| event_run_id(&e.event) == "live")
        .count();
    assert_eq!(live, 3 * PER_WRITER + 1, "no append was lost to a prune");
}

#[test]
fn an_interrupted_prune_still_verifies_and_can_be_repeated() {
    let (_d, c, _a) = three_runs();
    // The anchor was written, the log not rewritten yet.
    let lines = audit::read_lines(&c).unwrap();
    let last = &lines[3].entry;
    let before = std::fs::read(audit::events_path(&c)).unwrap();
    execute(&c, &runs_req(&["run-a"])).unwrap();
    let anchor = std::fs::read(audit::anchor_path(&c)).unwrap();
    std::fs::write(audit::events_path(&c), &before).unwrap();
    assert_eq!(
        serde_json::from_slice::<audit::Anchor>(&anchor)
            .unwrap()
            .hash,
        last.hash
    );
    let v = audit::verify(&c).unwrap();
    assert!(v.ok, "{v:?}");
    // Redoing the prune finishes the job.
    execute(&c, &runs_req(&["run-a"])).unwrap();
    assert!(audit::verify(&c).unwrap().ok);
}
