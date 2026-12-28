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

mod cases;
