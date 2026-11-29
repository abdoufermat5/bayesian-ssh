use super::{
    analysis, call, cmd_call, fixture, host, is_allow, is_deny, operate, path_call, reason,
};
use crate::services::ai::types::{
    Decision, Grant, JailKind, PolicyEngine, Profile, RiskTag, ToolName,
};
use chrono::Utc;

fn grant(tool: ToolName, hosts: &str, target: Option<&str>, run: Option<&str>) -> Grant {
    Grant {
        grant_id: "g1".into(),
        run_id: run.map(String::from),
        tool,
        hosts: hosts.into(),
        target: target.map(String::from),
        expires_at: (Utc::now() + chrono::Duration::minutes(30)).to_rfc3339(),
    }
}

#[test]
fn grant_turns_ask_into_allow() {
    let fx = fixture();
    fx.store
        .add_grant(&grant(
            ToolName::EditFile,
            "web-*",
            Some("/etc/nginx/**"),
            None,
        ))
        .unwrap();
    let h = host("web-1", &["staging"], JailKind::None);
    let d = fx.engine.decide(
        &operate(),
        &path_call(ToolName::EditFile, "web-1", "/etc/nginx/a.conf"),
        None,
        &h,
    );
    assert!(is_allow(&d), "{d:?}");
    assert!(reason(&d).contains("grant: g1"));
}

#[test]
fn grant_for_another_tool_host_or_target_does_not_apply() {
    let fx = fixture();
    fx.store
        .add_grant(&grant(
            ToolName::EditFile,
            "web-*",
            Some("/etc/nginx/**"),
            None,
        ))
        .unwrap();
    let h = host("web-1", &["staging"], JailKind::None);
    let p = operate();
    let d = fx.engine.decide(
        &p,
        &path_call(ToolName::EditFile, "web-1", "/etc/other/a"),
        None,
        &h,
    );
    assert!(matches!(d, Decision::Ask { .. }));
    let d = fx
        .engine
        .decide(&p, &call(ToolName::Service, Some("web-1")), None, &h);
    assert!(matches!(d, Decision::Ask { .. }));
    let h2 = host("app-1", &["staging"], JailKind::None);
    let d = fx.engine.decide(
        &p,
        &path_call(ToolName::EditFile, "app-1", "/etc/nginx/a"),
        None,
        &h2,
    );
    assert!(matches!(d, Decision::Ask { .. }));
}

#[test]
fn grant_for_service_unit() {
    let fx = fixture();
    fx.store
        .add_grant(&grant(ToolName::Service, "*", Some("nginx*"), Some("run1")))
        .unwrap();
    let h = host("web-1", &["staging"], JailKind::None);
    let mut c = call(ToolName::Service, Some("web-1"));
    c.args = serde_json::json!({"unit": "nginx.service", "action": "reload"});
    assert!(is_allow(&fx.engine.decide(&operate(), &c, None, &h)));
    c.args = serde_json::json!({"unit": "postgres.service"});
    assert!(matches!(
        fx.engine.decide(&operate(), &c, None, &h),
        Decision::Ask { .. }
    ));
}

#[test]
fn grant_of_another_run_is_ignored() {
    let fx = fixture();
    fx.store
        .add_grant(&grant(ToolName::Service, "*", None, Some("other-run")))
        .unwrap();
    let h = host("web-1", &["staging"], JailKind::None);
    let d = fx.engine.decide(
        &operate(),
        &call(ToolName::Service, Some("web-1")),
        None,
        &h,
    );
    assert!(matches!(d, Decision::Ask { .. }));
}

#[test]
fn revoked_and_expired_grants_do_not_apply() {
    let fx = fixture();
    fx.store
        .add_grant(&grant(ToolName::Service, "*", None, None))
        .unwrap();
    fx.store.revoke_grant("g1").unwrap();
    let mut old = grant(ToolName::Service, "*", None, None);
    old.grant_id = "g2".into();
    old.expires_at = (Utc::now() - chrono::Duration::minutes(1)).to_rfc3339();
    fx.store.add_grant(&old).unwrap();
    let h = host("web-1", &["staging"], JailKind::None);
    let d = fx.engine.decide(
        &operate(),
        &call(ToolName::Service, Some("web-1")),
        None,
        &h,
    );
    assert!(matches!(d, Decision::Ask { .. }));
}

#[test]
fn grant_never_overrides_deny() {
    let fx = fixture();
    fx.store
        .add_grant(&grant(ToolName::Run, "*", None, None))
        .unwrap();
    let h = host("web-1", &["staging"], JailKind::None);
    let a = analysis("rm", &["-rf", "/"], &[RiskTag::Destructive]);
    let d = fx.engine.decide(
        &operate(),
        &cmd_call(ToolName::Run, "web-1", "rm -rf /"),
        Some(&a),
        &h,
    );
    assert!(is_deny(&d), "{d:?}");
    // and not over the observe profile either
    let mut p = operate();
    p.profile = Profile::Observe;
    let d = fx
        .engine
        .decide(&p, &cmd_call(ToolName::Run, "web-1", "ls"), None, &h);
    assert!(is_deny(&d));
}
