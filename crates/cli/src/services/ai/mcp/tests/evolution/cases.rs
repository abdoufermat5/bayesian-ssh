use super::*;

#[tokio::test]
async fn fetch_artifact_streams_within_cap_and_rejects_oversize_and_deny_paths() {
    let rk = real_policy_kit(observe_policy(), false);
    let payload = b"nginx error dump\nline 2\n";
    rk.files.files.lock().unwrap().insert(
        ("web-1".into(), "/var/log/dump.bin".into()),
        payload.to_vec(),
    );
    rk.exec.on(
        "readlink -f -- '/var/log/dump.bin'",
        "/var/log/dump.bin\n",
        0,
    );

    // Allowed in observe profile when inside read_paths.
    let v = tools::call(
        &rk.ctx,
        "fetch_artifact",
        json!({ "host": "web-1", "remote_path": "/var/log/dump.bin" }),
    )
    .await
    .unwrap();
    let local_path = PathBuf::from(v["path"].as_str().unwrap());
    assert!(local_path.starts_with(artifacts_dir(&rk.ctx)));
    assert!(local_path.exists());
    assert_eq!(std::fs::read(&local_path).unwrap(), payload);
    assert_eq!(v["bytes"], payload.len() as u64);
    assert_eq!(v["sha256"], sha256_hex(payload));

    // Hard 25 MiB streaming cap aborts early and leaves no partial artifact file.
    let too_big = vec![b'x'; (FETCH_ARTIFACT_MAX_BYTES as usize) + 1];
    rk.files
        .files
        .lock()
        .unwrap()
        .insert(("web-1".into(), "/var/log/huge.bin".into()), too_big);
    rk.exec.on(
        "readlink -f -- '/var/log/huge.bin'",
        "/var/log/huge.bin\n",
        0,
    );
    let e = tools::call(
        &rk.ctx,
        "fetch_artifact",
        json!({ "host": "web-1", "remote_path": "/var/log/huge.bin" }),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&e, ToolError::Failed(m) if m.contains("exceeding") || m.contains("cap")),
        "{e}"
    );
    assert!(
        !artifacts_dir(&rk.ctx).join("huge.bin").exists(),
        "oversize fetch must not leave an artifact behind"
    );

    // Direct deny_paths rejection.
    let e = tools::call(
        &rk.ctx,
        "fetch_artifact",
        json!({ "host": "web-1", "remote_path": "/etc/shadow" }),
    )
    .await
    .unwrap_err();
    assert!(matches!(e, ToolError::Denied(_)), "{e}");

    // Symlink inside read_paths pointing at deny_paths is rejected.
    rk.exec.on(
        "readlink -f -- '/var/log/sneaky'",
        "/root/.ssh/id_ed25519\n",
        0,
    );
    let e = tools::call(
        &rk.ctx,
        "fetch_artifact",
        json!({ "host": "web-1", "remote_path": "/var/log/sneaky" }),
    )
    .await
    .unwrap_err();
    assert!(matches!(e, ToolError::Denied(_)), "{e}");

    // Path outside read_paths asks for approval (not silently allowed).
    rk.files
        .put("web-1", "/opt/private/report.txt", "hello report");
    rk.exec.on(
        "readlink -f -- '/opt/private/report.txt'",
        "/opt/private/report.txt\n",
        0,
    );
    rk.broker.push(ApprovalOutcome::Denied {
        by: "alice".into(),
        reason: Some("outside read_paths".into()),
    });
    let e = tools::call(
        &rk.ctx,
        "fetch_artifact",
        json!({ "host": "web-1", "remote_path": "/opt/private/report.txt" }),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&e, ToolError::Denied(m) if m.contains("alice")),
        "{e}"
    );
    assert_eq!(rk.broker.count(), 1);
}

#[tokio::test]
async fn push_file_enforces_paths_approval_budget_and_creates_undo_backup() {
    let mut p = operate_policy();
    p.write_paths = vec!["/etc/nginx/**".into()];
    p.budgets.changes_per_run = 2;
    let rk = real_policy_kit(p, false);

    let local_ok = rk.tmp.path().join("nginx.conf");
    std::fs::write(&local_ok, "worker_processes 4;\n").unwrap();
    let local_env = rk.tmp.path().join(".env");
    std::fs::write(&local_env, "SECRET=123\n").unwrap();

    // Local sensitive path matching deny_paths is rejected.
    let e = tools::call(
        &rk.ctx,
        "push_file",
        json!({
            "host": "web-1",
            "local_path": local_env.to_str().unwrap(),
            "remote_path": "/etc/nginx/app.conf"
        }),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&e, ToolError::Denied(m) if m.contains("local_path")),
        "{e}"
    );

    // Local symlink pointing to a sensitive path matching deny_paths is also rejected.
    #[cfg(unix)]
    {
        let local_link = rk.tmp.path().join("harmless.txt");
        std::os::unix::fs::symlink(&local_env, &local_link).unwrap();
        let e = tools::call(
            &rk.ctx,
            "push_file",
            json!({
                "host": "web-1",
                "local_path": local_link.to_str().unwrap(),
                "remote_path": "/etc/nginx/app.conf"
            }),
        )
        .await
        .unwrap_err();
        assert!(
            matches!(&e, ToolError::Denied(m) if m.contains("local_path")),
            "{e}"
        );
    }

    // Remote path outside write_paths is denied before approval or budget consumption.
    let e = tools::call(
        &rk.ctx,
        "push_file",
        json!({
            "host": "web-1",
            "local_path": local_ok.to_str().unwrap(),
            "remote_path": "/var/www/index.html"
        }),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&e, ToolError::Denied(m) if m.contains("write_paths")),
        "{e}"
    );
    assert_eq!(rk.broker.count(), 0);

    // Existing remote target is backed up, uploaded after approval, and restored via `undo`.
    rk.files
        .put("web-1", "/etc/nginx/app.conf", "worker_processes 1;\n");
    let v = tools::call(
        &rk.ctx,
        "push_file",
        json!({
            "host": "web-1",
            "local_path": local_ok.to_str().unwrap(),
            "remote_path": "/etc/nginx/app.conf"
        }),
    )
    .await
    .unwrap();
    assert_eq!(v["status"], "applied");
    assert_eq!(rk.broker.count(), 1, "push_file asks for approval");
    assert_eq!(
        rk.files.get("web-1", "/etc/nginx/app.conf").as_deref(),
        Some("worker_processes 4;\n")
    );
    assert!(v["remote_backup"].as_str().is_some());
    assert!(
        rk.exec
            .commands()
            .iter()
            .any(|c| c.contains("/var/tmp/bssh-agent-backups/") && c.contains("cp -p"))
    );

    // Undo restores the original file content (uses the 2nd change budget slot).
    let change_id = v["change_id"].as_str().unwrap();
    let u = tools::call(&rk.ctx, "undo", json!({ "change_id": change_id }))
        .await
        .unwrap();
    assert_eq!(u["status"], "undone", "{u}");
    assert_eq!(
        rk.files.get("web-1", "/etc/nginx/app.conf").as_deref(),
        Some("worker_processes 1;\n")
    );

    // Change budget (2) is now exhausted -> refused before asking a human.
    let before_broker = rk.broker.count();
    let e = tools::call(
        &rk.ctx,
        "push_file",
        json!({
            "host": "web-1",
            "local_path": local_ok.to_str().unwrap(),
            "remote_path": "/etc/nginx/app.conf"
        }),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&e, ToolError::Denied(m) if m.contains("budget")),
        "{e}"
    );
    assert_eq!(rk.broker.count(), before_broker);
}

#[tokio::test]
async fn handoff_session_logs_signed_audit_event_and_notifies_ipc_subscribers() {
    let rk = real_policy_kit(observe_policy(), true);

    // Out-of-scope host is rejected cleanly.
    let e = tools::call(
        &rk.ctx,
        "handoff_session",
        json!({ "host": "vault-1", "summary": "take over" }),
    )
    .await
    .unwrap_err();
    assert!(matches!(e, ToolError::Invalid(_)), "{e}");

    // Without a connected Desktop/watcher subscriber -> status: "logged".
    let v1 = tools::call(
        &rk.ctx,
        "handoff_session",
        json!({
            "host": "web-1",
            "summary": "nginx returns 502 on /api",
            "cwd": "/etc/nginx",
            "suggested_command": "nginx -t && systemctl status nginx"
        }),
    )
    .await
    .unwrap();
    assert_eq!(v1["status"], "logged");
    assert!(v1["handoff_id"].as_str().unwrap().starts_with("handoff-"));
    assert_eq!(v1["host"], "web-1");
    assert_eq!(v1["cwd"], "/etc/nginx");
    assert_eq!(
        v1["suggested_command"],
        "nginx -t && systemctl status nginx"
    );

    // With a connected IPC event subscriber -> status: "sent" and event received over IPC.
    let mut rx = rk.ctx.subscribe();
    let v2 = tools::call(
        &rk.ctx,
        "handoff_session",
        json!({
            "host": "web-2",
            "summary": "high CPU in worker pool"
        }),
    )
    .await
    .unwrap();
    assert_eq!(v2["status"], "sent");
    let pushed = rx.recv().await.unwrap();
    match pushed {
        AiEvent::Call { call, decision } => {
            assert_eq!(call.tool, ToolName::HandoffSession);
            assert_eq!(call.host.as_deref(), Some("web-2"));
            assert!(matches!(decision, Decision::Allow { .. }));
            let payload: HandoffPayload = serde_json::from_value(call.args).unwrap();
            assert_eq!(payload.handoff_id, v2["handoff_id"].as_str().unwrap());
            assert_eq!(payload.summary, "high CPU in worker pool");
        }
        other => panic!("expected AiEvent::Call for handoff, got {other:?}"),
    }

    // Signed audit chain verifies cleanly and contains both handoff events.
    let report = audit::verify(&rk.ctx.config).unwrap();
    assert!(report.ok, "{report:?}");
    let entries = audit::read_entries(&rk.ctx.config).unwrap();
    let handoffs: Vec<_> = entries
        .iter()
        .filter(|e| {
            matches!(
                &e.event,
                AiEvent::Call { call, .. } if call.tool == ToolName::HandoffSession
            )
        })
        .collect();
    assert_eq!(handoffs.len(), 2);
}

#[tokio::test]
async fn list_snippets_reads_db_filters_and_redacts_secrets() {
    let rk = real_policy_kit(observe_policy(), false);
    let db = Database::new(&rk.ctx.config).unwrap();

    db.add_snippet(&Snippet::new(
        "nginx-reload".into(),
        "nginx -t && systemctl reload nginx".into(),
        Some("Test and reload nginx".into()),
        vec![],
        vec!["web".into(), "nginx".into()],
        SnippetRisk::Mutating,
    ))
    .unwrap();
    db.add_snippet(&Snippet::new(
        "db-ping".into(),
        "PGPASSWORD=hunter2 psql -h {{host}} -c 'SELECT 1'".into(),
        Some("Ping postgres with hunter2".into()),
        vec![SnippetParam {
            name: "host".into(),
            description: Some("target host".into()),
            default: Some("hunter2-db".into()),
            required: false,
            choices: vec![],
            raw: false,
        }],
        vec!["db".into()],
        SnippetRisk::Readonly,
    ))
    .unwrap();

    // Unfiltered returns both, with `hunter2` redacted.
    let v = tools::call(&rk.ctx, "list_snippets", json!({}))
        .await
        .unwrap();
    assert_eq!(v["count"], 2);
    let serialized = v.to_string();
    assert!(
        !serialized.contains("hunter2"),
        "secrets must be redacted: {serialized}"
    );
    assert!(serialized.contains("«redacted:vault-secret»"));
    assert_eq!(v["redactions"][0]["kind"], "vault-secret");
    assert_eq!(v["redactions"][0]["count"], 3);

    // Tag filter
    let by_tag = tools::call(&rk.ctx, "list_snippets", json!({ "tag": "nginx" }))
        .await
        .unwrap();
    assert_eq!(by_tag["count"], 1);
    assert_eq!(by_tag["snippets"][0]["name"], "nginx-reload");
    assert_eq!(by_tag["snippets"][0]["risk"], "mutating");

    // Query filter
    let by_query = tools::call(&rk.ctx, "list_snippets", json!({ "query": "psql" }))
        .await
        .unwrap();
    assert_eq!(by_query["count"], 1);
    assert_eq!(by_query["snippets"][0]["name"], "db-ping");

    // Ensure FakeEngine kit compatibility as well (sanity check with ask_writes).
    let k = kit(policy(), ask_writes(), hosts());
    let empty = call(&k, "list_snippets", json!({})).await.unwrap();
    assert_eq!(empty["count"], 0);
}
