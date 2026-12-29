use super::*;

#[tokio::test]
async fn run_readonly_refuses_writes_without_a_jail_and_redacts() {
    let k = std_kit();
    k.exec.on("cat /etc/motd", "welcome hunter2", 0);
    let v = call(
        &k,
        "run_readonly",
        json!({ "host": "web-1", "command": "cat /etc/motd" }),
    )
    .await
    .unwrap();
    assert_eq!(v["exit_code"], 0);
    assert_eq!(v["jailed"], false);
    assert_eq!(v["untrusted_output"], "welcome «redacted:vault-secret»");
    assert_eq!(v["redactions"][0]["count"], 1);

    // Not provably read-only on a host with no jail: a human approves the exact call.
    k.broker.push(ApprovalOutcome::Denied {
        by: "alice".into(),
        reason: Some("no".into()),
    });
    let e = call(
        &k,
        "run_readonly",
        json!({ "host": "web-1", "command": "rm -rf /tmp/x" }),
    )
    .await
    .unwrap_err();
    assert!(matches!(e, ToolError::Denied(_)), "{e}");
    assert!(!k.exec.commands().iter().any(|c| c.contains("rm -rf")));
    assert_eq!(k.broker.count(), 1);
    let asked = k.broker.requests.lock().unwrap()[0].clone();
    assert!(matches!(
        &asked.subject,
        ApprovalSubject::Call { call, .. }
            if call.host.as_deref() == Some("web-1")
                && call.command.as_deref() == Some("rm -rf /tmp/x")
    ));

    // Approved, it runs.
    call(
        &k,
        "run_readonly",
        json!({ "host": "web-1", "command": "rm -rf /tmp/x" }),
    )
    .await
    .unwrap();
    assert!(k.exec.commands().iter().any(|c| c == "rm -rf /tmp/x"));
}

#[tokio::test]
async fn huge_commands_are_rejected_before_analysis() {
    let k = std_kit();
    // 1 MiB of glob characters: an analyzer/glob matcher must never see this.
    let giant = format!("cat {}", "*".repeat(1024 * 1024));
    let start = std::time::Instant::now();
    for tool in ["run_readonly", "run", "run_many"] {
        let args = if tool == "run_many" {
            json!({ "tag": "web", "command": giant.clone() })
        } else {
            json!({ "host": "web-1", "command": giant.clone() })
        };
        let e = call(&k, tool, args).await.unwrap_err();
        assert!(
            matches!(&e, ToolError::Invalid(m) if m.contains("longer than")),
            "{tool}: {e}"
        );
    }
    assert!(start.elapsed().as_secs() < 2, "{:?}", start.elapsed());
    assert!(k.exec.commands().is_empty(), "nothing may run");
}

#[tokio::test]
async fn result_events_hash_the_redacted_output() {
    let k = std_kit();
    k.exec.on("cat /f", "x hunter2 y", 0);
    call(
        &k,
        "run_readonly",
        json!({ "host": "web-1", "command": "cat /f" }),
    )
    .await
    .unwrap();
    let ev = k.audit.events();
    let kinds: Vec<&str> = ev
        .iter()
        .map(|e| match e {
            AiEvent::RunStarted { .. } => "start",
            AiEvent::Call { .. } => "call",
            AiEvent::Result { .. } => "result",
            _ => "other",
        })
        .collect();
    // start, then list of probe-free events: call before result
    let call_ix = kinds.iter().position(|k| *k == "call").unwrap();
    let res_ix = kinds.iter().rposition(|k| *k == "result").unwrap();
    assert!(call_ix < res_ix);
    let AiEvent::Result {
        output_sha256,
        redactions,
        exit_code,
        ..
    } = &ev[res_ix]
    else {
        panic!()
    };
    assert_eq!(*exit_code, Some(0));
    assert_eq!(redactions[0].kind, "vault-secret");
    let expect = crate::services::ai::mcp::util::sha256_hex(
        "x «redacted:vault-secret» y\n--stderr--\n".as_bytes(),
    );
    assert_eq!(output_sha256, &expect);
}

#[tokio::test]
async fn run_many_fans_out_by_tag() {
    let k = std_kit();
    k.exec.on("uptime", "up 1 day", 0);
    let v = call(&k, "run_many", json!({ "tag": "web", "command": "uptime" }))
        .await
        .unwrap();
    assert_eq!(v["count"], 2);
    assert_eq!(v["results"][0]["host"], "web-1");
    assert_eq!(v["results"][1]["result"]["untrusted_output"], "up 1 day");
    assert!(
        call(
            &k,
            "run_many",
            json!({ "tag": "hidden", "command": "uptime" })
        )
        .await
        .is_err()
    );
    // A non-read-only command asks once for every host; a denial runs nothing.
    k.broker.push(ApprovalOutcome::Denied {
        by: "alice".into(),
        reason: Some("not now".into()),
    });
    let e = call(&k, "run_many", json!({ "tag": "web", "command": "reboot" }))
        .await
        .unwrap_err();
    assert!(matches!(e, ToolError::Denied(_)), "{e}");
    assert!(!k.exec.commands().iter().any(|c| c == "reboot"));
    assert_eq!(k.broker.count(), 1, "one request for the whole call");
    let asked = k.broker.requests.lock().unwrap()[0].clone();
    let hosts: Vec<&str> = match &asked.subject {
        ApprovalSubject::Call { call, .. } => call.args["hosts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect(),
        other => panic!("{other:?}"),
    };
    assert_eq!(hosts, ["web-1", "web-2"]);

    // Approved once, it runs on both hosts.
    let v = call(&k, "run_many", json!({ "tag": "web", "command": "reboot" }))
        .await
        .unwrap();
    assert_eq!(v["results"][0]["ok"], true);
    assert_eq!(
        k.exec.commands().iter().filter(|c| *c == "reboot").count(),
        2
    );
}

#[tokio::test]
async fn jailed_hosts_run_readonly_inside_the_jail_and_certified_hosts_write_with_certs() {
    let k = std_kit();
    k.ctx
        .prime_enforcement(
            "web-1",
            Enforcement {
                jail: JailKind::Landlock,
                certificates: true,
                agent_user: true,
            },
        )
        .await;
    // In a jail the command need not be provably read-only: the jail is the boundary.
    let v = call(
        &k,
        "run_readonly",
        json!({ "host": "web-1", "command": "make report" }),
    )
    .await
    .unwrap();
    assert_eq!(v["jailed"], true);
    let v = call(&k, "observe", json!({ "host": "web-1", "what": "memory" })).await;
    assert!(v.is_err()); // unparsable fake output, but it must have run jailed
    let raw = k.exec.raw();
    assert!(
        raw.iter()
            .filter(|(c, _)| c == "make report" || c.contains("free -b"))
            .all(|(_, m)| *m == ExecMode::JailedAsAgent(JailKind::Landlock))
    );

    call(
        &k,
        "run",
        json!({ "host": "web-1", "command": "touch /tmp/x" }),
    )
    .await
    .unwrap();
    assert!(
        k.exec
            .raw()
            .iter()
            .any(|(c, m)| c == "touch /tmp/x" && *m == ExecMode::Certified)
    );
    // Another host stays plain.
    call(
        &k,
        "run",
        json!({ "host": "web-2", "command": "touch /tmp/y" }),
    )
    .await
    .unwrap();
    assert!(
        k.exec
            .raw()
            .iter()
            .any(|(c, m)| c == "touch /tmp/y" && *m == ExecMode::Plain)
    );
}

#[tokio::test]
async fn schedule_read_tools_list_get_history_and_redact_secrets() {
    let tmp = tempfile::tempdir().unwrap();
    let config = AppConfig {
        database_path: tmp.path().join("bssh.db"),
        ..AppConfig::default()
    };
    let store = Arc::new(AiStore::open(&config).unwrap());
    let mut pol = builtin_profile(Profile::Observe);
    pol.scope.tags = vec!["prod".into()];
    let deps = RunDeps {
        hosts: Arc::new(StaticHosts(hosts())),
        files: FakeFiles::new(),
        executor: FakeExecutor::new(),
        broker: FakeBroker::new(),
        analyzer: Arc::new(SimpleAnalyzer),
        redactor: Arc::new(MaskRedactor),
        engine: Arc::new(DefaultPolicyEngine::new(store)),
        audit: FakeAudit::new(),
        scope: Arc::new(crate::services::ai::policy::host_in_scope),
        elicitor: Some(Arc::new(McpElicitor::default())),
        tunnels: FakeTunnelOpener::new(),
    };
    let ctx = RunContext::new(config.clone(), "observe".into(), pol, deps);
    ctx.start("test-client 1.0");

    let db = Database::new(&config).unwrap();
    let now = Utc::now();
    let job_secret = ScheduledJob {
        id: Uuid::new_v4(),
        name: "nightly-hunter2".into(),
        description: "Check hunter2 status".into(),
        enabled: true,
        schedule_kind: ScheduleKind::Preset,
        schedule_expr: "daily_0200".into(),
        timezone: ScheduleTimezone::Utc,
        next_run_at: Some(now + chrono::Duration::hours(1)),
        last_run_at: Some(now - chrono::Duration::hours(1)),
        action: JobAction::Command {
            command: "echo TOKEN=hunter2".into(),
            shell: None,
        },
        target: TargetSelector::Tag("web".into()),
        allow_prod: false,
        allow_destructive: false,
        concurrency_policy: ConcurrencyPolicy::Skip,
        missed_run_policy: MissedRunPolicy::Skip,
        timeout_secs: 60,
        max_retries: 0,
        retry_backoff_secs: 30,
        ai_analysis_mode: AiAnalysisMode::OnFailure,
        notify: NotifyPolicy {
            enabled: true,
            secret_ref: Some("scheduler:webhook:secret".into()),
            ..NotifyPolicy::default()
        },
        created_at: now,
        updated_at: now,
    };
    let job_pqc = ScheduledJob {
        id: Uuid::new_v4(),
        name: "pqc-check".into(),
        description: "Fleet PQC audit".into(),
        enabled: false,
        schedule_kind: ScheduleKind::Cron,
        schedule_expr: "0 4 * * *".into(),
        timezone: ScheduleTimezone::Utc,
        next_run_at: None,
        last_run_at: None,
        action: JobAction::PqcAudit {
            fail_on_classical: false,
            include_local_audit: false,
        },
        target: TargetSelector::AllHosts,
        allow_prod: false,
        allow_destructive: false,
        concurrency_policy: ConcurrencyPolicy::Skip,
        missed_run_policy: MissedRunPolicy::Skip,
        timeout_secs: 60,
        max_retries: 0,
        retry_backoff_secs: 30,
        ai_analysis_mode: AiAnalysisMode::Off,
        notify: NotifyPolicy::default(),
        created_at: now,
        updated_at: now,
    };
    db.add_scheduled_job(&job_secret).unwrap();
    db.add_scheduled_job(&job_pqc).unwrap();

    let run = ScheduleRun {
        id: Uuid::new_v4(),
        job_id: job_secret.id,
        trigger_kind: TriggerKind::Scheduled,
        status: RunStatus::Failed,
        attempt: 1,
        runner_id: "runner-1".into(),
        lease_expires_at: None,
        started_at: now - chrono::Duration::minutes(5),
        finished_at: Some(now - chrono::Duration::minutes(4)),
        duration_ms: Some(1200),
        summary: "failed with hunter2".into(),
        ai_diagnosis: Some(ErrorDiagnosisResult {
            root_cause: "bad token hunter2".into(),
            explanation: "rotated hunter2".into(),
            suggested_fix: Some("update hunter2".into()),
            risk_level: "low".into(),
            redactions_applied: 0,
            used_llm: false,
        }),
        error_message: Some("exit 1 hunter2".into()),
    };
    db.insert_schedule_run(&run).unwrap();
    db.record_schedule_run_target(&ScheduleRunTarget {
        id: Uuid::new_v4(),
        run_id: run.id,
        target_name: "web-1".into(),
        connection_id: None,
        status: TargetRunStatus::Failed,
        exit_code: Some(1),
        duration_ms: Some(500),
        stdout_text: "stdout hunter2".into(),
        stderr_text: "stderr hunter2".into(),
        truncated: false,
    })
    .unwrap();
    drop(db);

    // 1. schedule_list unfiltered & filtered + redaction
    let list = tools::call(&ctx, "schedule_list", json!({})).await.unwrap();
    assert_eq!(list["count"], 2);
    assert!(!list.to_string().contains("hunter2"), "{list}");
    assert!(list.to_string().contains("«redacted:vault-secret»"));
    assert_eq!(list["redactions"][0]["kind"], "vault-secret");

    let filtered = tools::call(
        &ctx,
        "schedule_list",
        json!({ "enabled": false, "action_kind": ActionKind::PqcAudit.as_str(), "query": "pqc" }),
    )
    .await
    .unwrap();
    assert_eq!(filtered["count"], 1);
    assert_eq!(filtered["jobs"][0]["name"], "pqc-check");

    // 2. schedule_get redacts action & metadata and omits secret_ref
    let got = tools::call(&ctx, "schedule_get", json!({ "job": "nightly-hunter2" }))
        .await
        .unwrap();
    let got_str = got.to_string();
    assert!(!got_str.contains("hunter2"), "{got_str}");
    assert!(!got_str.contains("secret_ref"), "{got_str}");
    assert_eq!(got["notify_enabled"], true);
    assert_eq!(got["next_runs"].as_array().unwrap().len(), 5);
    assert_eq!(
        got["action"]["command"],
        "echo TOKEN=«redacted:vault-secret»"
    );

    // 3. schedule_history (runs + per-target detail) redacts all fields
    let hist = tools::call(
        &ctx,
        "schedule_history",
        json!({ "job": job_secret.id.to_string(), "limit": 10 }),
    )
    .await
    .unwrap();
    assert_eq!(hist["count"], 1);
    assert!(!hist.to_string().contains("hunter2"), "{hist}");
    assert_eq!(
        hist["runs"][0]["summary"],
        "failed with «redacted:vault-secret»"
    );

    let detail = tools::call(
        &ctx,
        "schedule_history",
        json!({ "run_id": run.id.to_string() }),
    )
    .await
    .unwrap();
    assert_eq!(detail["targets"].as_array().unwrap().len(), 1);
    assert!(!detail.to_string().contains("hunter2"), "{detail}");
    assert_eq!(
        detail["targets"][0]["untrusted_stdout"],
        "stdout «redacted:vault-secret»"
    );
    assert_eq!(
        detail["targets"][0]["untrusted_stderr"],
        "stderr «redacted:vault-secret»"
    );
}
