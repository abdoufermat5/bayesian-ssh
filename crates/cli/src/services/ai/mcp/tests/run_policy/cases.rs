use super::*;

#[tokio::test]
async fn run_ttl_ends_the_run() {
    let mut p = policy();
    p.budgets.run_ttl = "1s".into();
    let k = kit(p, allow_all(), hosts());
    call(&k, "status", json!({})).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
    let e = call(&k, "list_hosts", json!({})).await.unwrap_err();
    assert!(
        matches!(&e, ToolError::Denied(m) if m.contains("expired")),
        "{e}"
    );
    assert!(
        k.audit
            .events()
            .iter()
            .any(|e| matches!(e, AiEvent::RunEnded { .. }))
    );
}

#[tokio::test]
async fn stop_flag_blocks_everything() {
    let k = std_kit();
    k.ctx.stop("stopped by test");
    assert!(matches!(
        call(&k, "list_hosts", json!({})).await,
        Err(ToolError::Denied(_))
    ));
    k.ctx.stopped().await; // resolves immediately
}

#[tokio::test]
async fn request_access_widens_scope_after_approval() {
    let k = kit(policy(), ask_writes(), hosts());
    let args = json!({ "scope": { "hosts": ["vault-1"] }, "reason": "check the vault", "duration": "30m" });
    k.broker.push(ApprovalOutcome::Denied {
        by: "alice".into(),
        reason: None,
    });
    assert!(call(&k, "request_access", args.clone()).await.is_err());
    assert!(
        call(&k, "host_info", json!({ "host": "vault-1" }))
            .await
            .is_err()
    );

    let v = call(&k, "request_access", args).await.unwrap();
    assert_eq!(v["status"], "granted");
    assert_eq!(v["expires_in_secs"], 1800);
    let req = k.broker.requests.lock().unwrap().last().unwrap().clone();
    assert!(matches!(req.subject, ApprovalSubject::Access { .. }));
    let v = call(&k, "list_hosts", json!({})).await.unwrap();
    assert_eq!(v["count"], 3);
    let s = call(&k, "status", json!({})).await.unwrap();
    assert_eq!(s["access_grants"].as_array().unwrap().len(), 1);
    assert!(
        call(
            &k,
            "request_access",
            json!({ "scope": {}, "reason": "x", "duration": "1h" })
        )
        .await
        .is_err()
    );
    assert!(
        call(
            &k,
            "request_access",
            json!({ "scope": { "tags": ["a"] }, "reason": "x", "duration": "99h" })
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn status_reports_budgets() {
    let k = std_kit();
    let s = call(&k, "status", json!({})).await.unwrap();
    assert_eq!(s["client"], "test-client 1.0");
    assert_eq!(s["budgets"]["changes_left"], 10);
    assert_eq!(s["stopped"], false);
    assert!(s["changes"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn bad_arguments_are_invalid_requests() {
    let k = std_kit();
    for (tool, args) in [
        ("observe", json!({ "host": "web-1" })),
        (
            "run",
            json!({ "host": "web-1", "command": "ls", "extra": 1 }),
        ),
        ("nope", json!({})),
    ] {
        assert!(
            matches!(call(&k, tool, args).await, Err(ToolError::Invalid(_))),
            "{tool}"
        );
    }
}

#[tokio::test]
async fn yolo_runs_unjailed_unknown_reads_without_asking() {
    let mut p = policy();
    p.profile = Profile::Yolo;
    let k = kit(p, allow_all(), hosts());
    k.exec.on("pct exec", "ok", 0);

    // Not provably read-only, no jail: other profiles ask, yolo does not.
    call(
        &k,
        "run_readonly",
        json!({ "host": "web-1", "command": "pct exec 190 -- uptime" }),
    )
    .await
    .unwrap();
    let v = call(
        &k,
        "run_many",
        json!({ "tag": "web", "command": "pct exec 190 -- uptime" }),
    )
    .await
    .unwrap();
    assert_eq!(v["count"], 2);
    assert_eq!(k.broker.count(), 0, "yolo must not ask a human");
    assert_eq!(
        k.exec
            .commands()
            .iter()
            .filter(|c| c.as_str() == "pct exec 190 -- uptime")
            .count(),
        3
    );
}

struct RealSchedKit {
    ctx: Arc<RunContext>,
    broker: Arc<FakeBroker>,
    _tmp: tempfile::TempDir,
}

fn real_sched_kit(profile: Profile, changes_per_run: Option<u32>) -> RealSchedKit {
    let tmp = tempfile::tempdir().unwrap();
    let config = AppConfig {
        database_path: tmp.path().join("bssh.db"),
        ..AppConfig::default()
    };
    let store = Arc::new(AiStore::open(&config).unwrap());
    let mut pol = builtin_profile(profile);
    pol.scope.tags = vec!["prod".into()];
    if let Some(c) = changes_per_run {
        pol.budgets.changes_per_run = c;
    }
    let broker = FakeBroker::new();
    let deps = RunDeps {
        hosts: Arc::new(StaticHosts(hosts())),
        files: FakeFiles::new(),
        executor: FakeExecutor::new(),
        broker: broker.clone(),
        analyzer: Arc::new(SimpleAnalyzer),
        redactor: Arc::new(MaskRedactor),
        engine: Arc::new(DefaultPolicyEngine::new(store)),
        audit: FakeAudit::new(),
        scope: Arc::new(crate::services::ai::policy::host_in_scope),
        elicitor: Some(Arc::new(McpElicitor::default())),
        tunnels: FakeTunnelOpener::new(),
    };
    let ctx = RunContext::new(config, "test".into(), pol, deps);
    ctx.start("test-client 1.0");
    RealSchedKit {
        ctx,
        broker,
        _tmp: tmp,
    }
}

fn sample_create_args(name: &str, allow_prod: bool, allow_destructive: bool) -> serde_json::Value {
    json!({
        "name": name,
        "schedule_kind": "preset",
        "schedule_expr": "hourly",
        "action": { "kind": "ai_summary" },
        "target": { "kind": "workspace_local" },
        "allow_prod": allow_prod,
        "allow_destructive": allow_destructive,
    })
}

#[tokio::test]
async fn schedule_observe_denies_write_tools_even_dry_run() {
    let rk = real_sched_kit(Profile::Observe, None);
    for (tool, args) in [
        ("schedule_create", sample_create_args("job-1", false, false)),
        (
            "schedule_toggle",
            json!({ "job": "job-1", "enabled": false }),
        ),
        (
            "schedule_trigger",
            json!({ "job": "job-1", "dry_run": false }),
        ),
        (
            "schedule_trigger",
            json!({ "job": "job-1", "dry_run": true }),
        ),
    ] {
        let e = tools::call(&rk.ctx, tool, args).await.unwrap_err();
        assert!(
            matches!(&e, ToolError::Denied(m) if m.contains("profile.observe")),
            "{tool}: {e}"
        );
    }
    assert_eq!(rk.broker.count(), 0);
}

#[tokio::test]
async fn schedule_operate_asks_approval_and_dry_run_skips_budget() {
    let rk = real_sched_kit(Profile::Operate, Some(1));
    // 1. schedule_create requires approval and consumes the 1 change budget.
    let created = tools::call(
        &rk.ctx,
        "schedule_create",
        sample_create_args("health-job", false, false),
    )
    .await
    .unwrap();
    assert_eq!(created["name"], "health-job");
    assert_eq!(rk.broker.count(), 1);
    assert!(matches!(
        rk.broker.requests.lock().unwrap()[0].subject,
        ApprovalSubject::Call { .. }
    ));

    // 2. dry_run: true trigger is allowed WITHOUT approval and does NOT consume change budget.
    let dry = tools::call(
        &rk.ctx,
        "schedule_trigger",
        json!({ "job": "health-job", "dry_run": true }),
    )
    .await
    .unwrap();
    assert_eq!(dry["dry_run"], true);
    assert_eq!(dry["outcome"], "started");
    assert_eq!(rk.broker.count(), 1);

    // 3. Another write fails because the 1 change budget was exhausted by schedule_create.
    let e = tools::call(
        &rk.ctx,
        "schedule_toggle",
        json!({ "job": "health-job", "enabled": false }),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&e, ToolError::Denied(m) if m.contains("budget")),
        "{e}"
    );

    // 4. With higher budget, schedule_toggle and live schedule_trigger both ask approval.
    let rk2 = real_sched_kit(Profile::Operate, Some(5));
    tools::call(
        &rk2.ctx,
        "schedule_create",
        sample_create_args("live-job", false, false),
    )
    .await
    .unwrap();
    let toggled = tools::call(
        &rk2.ctx,
        "schedule_toggle",
        json!({ "job": "live-job", "enabled": false }),
    )
    .await
    .unwrap();
    assert_eq!(toggled["enabled"], false);
    let live = tools::call(
        &rk2.ctx,
        "schedule_trigger",
        json!({ "job": "live-job", "dry_run": false }),
    )
    .await
    .unwrap();
    assert_eq!(live["dry_run"], false);
    assert_eq!(live["outcome"], "started");
    assert_eq!(rk2.broker.count(), 3);
}

#[tokio::test]
async fn schedule_yolo_allows_plain_writes_but_asks_for_prod_or_destructive() {
    let rk = real_sched_kit(Profile::Yolo, None);

    // Plain create, toggle, and live trigger require zero approvals in Yolo.
    tools::call(
        &rk.ctx,
        "schedule_create",
        sample_create_args("yolo-plain", false, false),
    )
    .await
    .unwrap();
    tools::call(
        &rk.ctx,
        "schedule_toggle",
        json!({ "job": "yolo-plain", "enabled": true }),
    )
    .await
    .unwrap();
    tools::call(
        &rk.ctx,
        "schedule_trigger",
        json!({ "job": "yolo-plain", "dry_run": false }),
    )
    .await
    .unwrap();
    assert_eq!(rk.broker.count(), 0);

    // Creating with allow_prod: true MUST still ask human approval even in Yolo.
    rk.broker.push(ApprovalOutcome::Denied {
        by: "alice".into(),
        reason: Some("prod requires review".into()),
    });
    let e = tools::call(
        &rk.ctx,
        "schedule_create",
        sample_create_args("yolo-prod", true, false),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&e, ToolError::Denied(m) if m.contains("alice")),
        "{e}"
    );
    assert_eq!(rk.broker.count(), 1);
    assert!(
        Database::new(&rk.ctx.config)
            .unwrap()
            .scheduled_job("yolo-prod")
            .unwrap()
            .is_none()
    );

    // Creating with allow_destructive: true MUST also ask human approval in Yolo.
    let created = tools::call(
        &rk.ctx,
        "schedule_create",
        sample_create_args("yolo-destr", false, true),
    )
    .await
    .unwrap();
    assert_eq!(created["allow_destructive"], true);
    assert_eq!(rk.broker.count(), 2);
}

#[tokio::test]
async fn schedule_create_rejects_raw_webhook_url_fields() {
    let rk = real_sched_kit(Profile::Yolo, None);
    let mut top = sample_create_args("bad-webhook", false, false);
    top["webhook_url"] = json!("https://hooks.example.com/abc");
    let e = tools::call(&rk.ctx, "schedule_create", top)
        .await
        .unwrap_err();
    assert!(matches!(e, ToolError::Invalid(_)), "{e}");

    let nested = json!({
        "name": "bad-nested",
        "schedule_kind": "preset",
        "schedule_expr": "hourly",
        "action": { "kind": "ai_summary", "webhook_url": "https://hooks.example.com/abc" },
        "target": { "kind": "workspace_local" },
    });
    let e = tools::call(&rk.ctx, "schedule_create", nested)
        .await
        .unwrap_err();
    assert!(matches!(e, ToolError::Invalid(_)), "{e}");
    assert_eq!(rk.broker.count(), 0);
}
