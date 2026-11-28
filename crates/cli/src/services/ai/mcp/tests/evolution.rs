//! Tests for the 6 Track-5A MCP tools:
//! `handoff_session`, `fetch_artifact`, `push_file`, `open_tunnel`, `close_tunnel`, `list_snippets`.

use super::support::{call, hosts};
use crate::config::AppConfig;
use crate::database::Database;
use crate::models::{Snippet, SnippetParam, SnippetRisk};
use crate::services::ai::audit::{self, LocalAudit};
use crate::services::ai::ipc::HandoffPayload;
use crate::services::ai::mcp::context::{RunContext, RunDeps, StaticHosts, ToolError};
use crate::services::ai::mcp::server::McpElicitor;
use crate::services::ai::mcp::testkit::{
    FakeAudit, FakeBroker, FakeEngine, FakeExecutor, FakeFiles, FakeTunnelOpener, Kit,
    MaskRedactor, SimpleAnalyzer, ask_writes, kit, policy,
};
use crate::services::ai::mcp::tools::{self, FETCH_ARTIFACT_MAX_BYTES, artifacts_dir};
use crate::services::ai::mcp::util::sha256_hex;
use crate::services::ai::policy::{DefaultPolicyEngine, builtin_profile};
use crate::services::ai::store::AiStore;
use crate::services::ai::types::{
    AiEvent, ApprovalOutcome, AuditSink, Decision, Policy, Profile, ToolName,
};
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;

/// Build a test kit wired to the REAL `DefaultPolicyEngine` + `AiStore` (with optional real `LocalAudit`).
struct RealPolicyKit {
    ctx: Arc<RunContext>,
    exec: Arc<FakeExecutor>,
    files: Arc<FakeFiles>,
    broker: Arc<FakeBroker>,
    tunnels: Arc<FakeTunnelOpener>,
    tmp: tempfile::TempDir,
}

fn real_policy_kit(policy: Policy, use_local_audit: bool) -> RealPolicyKit {
    let tmp = tempfile::tempdir().unwrap();
    let mut config = AppConfig {
        database_path: tmp.path().join("bssh.db"),
        ..AppConfig::default()
    };
    config.ai.approval_timeout_secs = 5;
    let store = Arc::new(AiStore::open(&config).unwrap());
    let exec = FakeExecutor::new();
    let files = FakeFiles::new();
    let broker = FakeBroker::new();
    let fake_audit = FakeAudit::new();
    let audit_sink: Arc<dyn AuditSink> = if use_local_audit {
        Arc::new(LocalAudit::open(&config).unwrap())
    } else {
        fake_audit.clone()
    };
    let tunnels = FakeTunnelOpener::new();
    let deps = RunDeps {
        hosts: Arc::new(StaticHosts(hosts())),
        files: files.clone(),
        executor: exec.clone(),
        broker: broker.clone(),
        analyzer: Arc::new(SimpleAnalyzer),
        redactor: Arc::new(MaskRedactor),
        engine: Arc::new(DefaultPolicyEngine::new(store)),
        audit: audit_sink,
        scope: Arc::new(crate::services::ai::policy::host_in_scope),
        elicitor: Some(Arc::new(McpElicitor::default())),
        tunnels: tunnels.clone(),
    };
    let ctx = RunContext::new(config, "test".into(), policy, deps);
    ctx.start("test-client 1.0");
    RealPolicyKit {
        ctx,
        exec,
        files,
        broker,
        tunnels,
        tmp,
    }
}

fn operate_policy() -> Policy {
    let mut p = builtin_profile(Profile::Operate);
    p.scope.tags = vec!["prod".into()];
    p
}

fn observe_policy() -> Policy {
    let mut p = builtin_profile(Profile::Observe);
    p.scope.tags = vec!["prod".into()];
    p
}

#[test]
fn allow_tunnels_defaults_to_false_across_all_profiles() {
    for profile in [
        Profile::Observe,
        Profile::Operate,
        Profile::Oncall,
        Profile::Yolo,
    ] {
        let p = builtin_profile(profile.clone());
        assert!(
            !p.allow_tunnels,
            "{profile:?} must default allow_tunnels to false"
        );
    }
    let parsed: Policy = serde_json::from_str(r#"{"profile":"yolo"}"#).unwrap();
    assert!(!parsed.allow_tunnels);
}

#[tokio::test]
async fn observe_profile_refuses_push_file_and_tunnel_tools() {
    let mut p = observe_policy();
    // Even if someone sets allow_tunnels: true on observe, observe still refuses tunnels.
    p.allow_tunnels = true;
    let rk = real_policy_kit(p, false);
    let local_file = rk.tmp.path().join("payload.txt");
    std::fs::write(&local_file, "hello").unwrap();

    let e = tools::call(
        &rk.ctx,
        "push_file",
        json!({
            "host": "web-1",
            "local_path": local_file.to_str().unwrap(),
            "remote_path": "/srv/app.conf"
        }),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&e, ToolError::Denied(m) if m.contains("profile.observe")),
        "{e}"
    );
    assert!(rk.files.get("web-1", "/srv/app.conf").is_none());

    let e = tools::call(
        &rk.ctx,
        "open_tunnel",
        json!({ "host": "web-1", "remote_host": "127.0.0.1", "remote_port": 5432 }),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&e, ToolError::Denied(m) if m.contains("profile.observe")),
        "{e}"
    );
    assert_eq!(rk.tunnels.open_count(), 0);

    let e = tools::call(&rk.ctx, "close_tunnel", json!({ "tunnel_id": "tun-1234" }))
        .await
        .unwrap_err();
    assert!(
        matches!(&e, ToolError::Denied(m) if m.contains("profile.observe")),
        "{e}"
    );
}

#[tokio::test]
async fn tunnels_are_refused_by_default_until_allow_tunnels_is_opted_in() {
    for profile in [Profile::Operate, Profile::Oncall, Profile::Yolo] {
        let mut p = builtin_profile(profile.clone());
        p.scope.tags = vec!["prod".into()];
        assert!(!p.allow_tunnels);
        let rk = real_policy_kit(p, false);

        let e = tools::call(
            &rk.ctx,
            "open_tunnel",
            json!({ "host": "web-1", "remote_host": "127.0.0.1", "remote_port": 6379 }),
        )
        .await
        .unwrap_err();
        assert!(
            matches!(&e, ToolError::Denied(m) if m.contains("allow_tunnels")),
            "{profile:?}: {e}"
        );
        assert_eq!(rk.tunnels.open_count(), 0);

        let e = tools::call(&rk.ctx, "close_tunnel", json!({ "tunnel_id": "tun-1" }))
            .await
            .unwrap_err();
        assert!(
            matches!(&e, ToolError::Denied(m) if m.contains("allow_tunnels")),
            "{profile:?}: {e}"
        );
    }
}

#[tokio::test]
async fn open_tunnel_enforces_loopback_only_and_four_tunnel_cap() {
    let mut p = operate_policy();
    p.allow_tunnels = true;
    let rk = real_policy_kit(p, false);

    // Schema rejects bind_host / reverse arguments so 0.0.0.0 and -R are impossible.
    let e = tools::call(
        &rk.ctx,
        "open_tunnel",
        json!({
            "host": "web-1",
            "bind_host": "0.0.0.0",
            "remote_host": "127.0.0.1",
            "remote_port": 5432
        }),
    )
    .await
    .unwrap_err();
    assert!(matches!(e, ToolError::Invalid(_)), "{e}");

    let e = tools::call(
        &rk.ctx,
        "open_tunnel",
        json!({
            "host": "web-1",
            "remote_host": "127.0.0.1",
            "remote_port": 0
        }),
    )
    .await
    .unwrap_err();
    assert!(matches!(e, ToolError::Invalid(_)), "{e}");

    // Open 4 active tunnels (max cap).
    let mut ids = Vec::new();
    for i in 0..4 {
        let v = tools::call(
            &rk.ctx,
            "open_tunnel",
            json!({
                "host": "web-1",
                "remote_host": "127.0.0.1",
                "remote_port": 5400 + i
            }),
        )
        .await
        .unwrap();
        assert_eq!(v["bind_host"], "127.0.0.1");
        assert!(v["local_addr"].as_str().unwrap().starts_with("127.0.0.1:"));
        assert_eq!(v["active_tunnels"], i + 1);
        assert_eq!(v["max_tunnels"], 4);
        let rec = &rk.tunnels.opened.lock().unwrap()[i as usize];
        assert_eq!(rec.host, "web-1");
        assert_eq!(rec.remote_host, "127.0.0.1");
        assert_eq!(rec.remote_port, 5400 + i as u16);
        assert_eq!(v["local_port"], rec.local_port);
        ids.push(v["tunnel_id"].as_str().unwrap().to_string());
    }
    assert_eq!(rk.tunnels.live_count(), 4);

    // 5th tunnel is refused cleanly without opening another forward.
    let e = tools::call(
        &rk.ctx,
        "open_tunnel",
        json!({ "host": "web-1", "remote_host": "127.0.0.1", "remote_port": 9999 }),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&e, ToolError::Denied(m) if m.contains("at most 4")),
        "{e}"
    );
    assert_eq!(rk.tunnels.open_count(), 4);

    // Close one tunnel, then opening a replacement succeeds.
    let closed = tools::call(&rk.ctx, "close_tunnel", json!({ "tunnel_id": ids[0] }))
        .await
        .unwrap();
    assert_eq!(closed["status"], "closed");
    assert_eq!(closed["active_tunnels"], 3);
    tokio::task::yield_now().await;
    assert_eq!(rk.tunnels.live_count(), 3);

    let v5 = tools::call(
        &rk.ctx,
        "open_tunnel",
        json!({ "host": "web-1", "remote_host": "127.0.0.1", "remote_port": 9999 }),
    )
    .await
    .unwrap();
    assert_eq!(v5["active_tunnels"], 4);
    assert_eq!(rk.tunnels.live_count(), 4);
}

#[tokio::test]
async fn tunnels_are_forcibly_torn_down_on_stop_pause_timeout_and_drop() {
    // 1. Stop teardown
    let mut p = operate_policy();
    p.allow_tunnels = true;
    let rk = real_policy_kit(p, false);
    tools::call(
        &rk.ctx,
        "open_tunnel",
        json!({ "host": "web-1", "remote_host": "127.0.0.1", "remote_port": 8080 }),
    )
    .await
    .unwrap();
    assert_eq!(rk.tunnels.live_count(), 1);
    rk.ctx.stop("operator hit stop");
    tokio::task::yield_now().await;
    assert_eq!(rk.ctx.active_tunnel_count(), 0);
    assert_eq!(rk.tunnels.live_count(), 0);

    // 2. Circuit-breaker pause teardown
    let mut p = policy();
    p.profile = Profile::Operate;
    p.allow_tunnels = true;
    p.budgets.max_denials_per_min = 2;
    let k: Kit = kit(
        p,
        FakeEngine(Box::new(|c| {
            if c.tool == ToolName::OpenTunnel {
                Decision::Allow {
                    reason: "ok".into(),
                }
            } else {
                Decision::Deny {
                    reason: "policy says no".into(),
                }
            }
        })),
        hosts(),
    );
    call(
        &k,
        "open_tunnel",
        json!({ "host": "web-1", "remote_host": "127.0.0.1", "remote_port": 8081 }),
    )
    .await
    .unwrap();
    assert_eq!(k.tunnels.live_count(), 1);
    for _ in 0..2 {
        let _ = call(&k, "list_hosts", json!({})).await;
    }
    assert!(k.ctx.is_paused());
    tokio::task::yield_now().await;
    assert_eq!(k.ctx.active_tunnel_count(), 0);
    assert_eq!(k.tunnels.live_count(), 0);

    // 3. TTL timeout teardown (even without further tool calls)
    let mut p = operate_policy();
    p.allow_tunnels = true;
    p.budgets.run_ttl = "1s".into();
    let rk = real_policy_kit(p, false);
    tools::call(
        &rk.ctx,
        "open_tunnel",
        json!({ "host": "web-1", "remote_host": "127.0.0.1", "remote_port": 8082 }),
    )
    .await
    .unwrap();
    assert_eq!(rk.tunnels.live_count(), 1);
    tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
    assert!(rk.ctx.is_stopped());
    assert_eq!(rk.ctx.active_tunnel_count(), 0);
    assert_eq!(rk.tunnels.live_count(), 0);

    // 4. Drop teardown
    let mut p = operate_policy();
    p.allow_tunnels = true;
    let rk = real_policy_kit(p, false);
    tools::call(
        &rk.ctx,
        "open_tunnel",
        json!({ "host": "web-1", "remote_host": "127.0.0.1", "remote_port": 8083 }),
    )
    .await
    .unwrap();
    let tunnels_ref = rk.tunnels.clone();
    assert_eq!(tunnels_ref.live_count(), 1);
    drop(rk);
    tokio::task::yield_now().await;
    assert_eq!(tunnels_ref.live_count(), 0);
}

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
