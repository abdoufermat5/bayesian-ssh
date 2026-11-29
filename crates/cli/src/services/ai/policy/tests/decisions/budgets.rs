use super::{call, cmd_call, fixture, host, is_allow, is_deny, operate, path_call, reason};
use crate::services::ai::policy::{PROBE_LIMIT, circuit_breaker};
use crate::services::ai::types::{Decision, JailKind, PolicyEngine, ToolName};
use chrono::Utc;

#[test]
fn calls_per_min_budget_denies_over_limit() {
    let fx = fixture();
    let mut p = operate();
    p.budgets.calls_per_min = 3;
    let h = host("web-1", &["staging"], JailKind::None);
    let c = call(ToolName::Observe, Some("web-1"));
    for _ in 0..3 {
        assert!(is_allow(&fx.engine.decide(&p, &c, None, &h)));
    }
    let d = fx.engine.decide(&p, &c, None, &h);
    assert!(is_deny(&d));
    assert!(reason(&d).contains("budget.calls_per_min"));
}

#[test]
fn calls_per_min_zero_means_unlimited() {
    let fx = fixture();
    let mut p = operate();
    p.budgets.calls_per_min = 0;
    let h = host("web-1", &["staging"], JailKind::None);
    for _ in 0..50 {
        assert!(is_allow(&fx.engine.decide(
            &p,
            &call(ToolName::Observe, Some("web-1")),
            None,
            &h
        )));
    }
}

#[test]
fn calls_budget_is_per_run() {
    let fx = fixture();
    let mut p = operate();
    p.budgets.calls_per_min = 1;
    let h = host("web-1", &["staging"], JailKind::None);
    let mut c = call(ToolName::Observe, Some("web-1"));
    assert!(is_allow(&fx.engine.decide(&p, &c, None, &h)));
    c.run_id = "run2".into();
    assert!(is_allow(&fx.engine.decide(&p, &c, None, &h)));
}

#[test]
fn changes_per_run_budget_denies_writes_only() {
    let fx = fixture();
    let mut p = operate();
    p.budgets.changes_per_run = 2;
    let h = host("web-1", &["staging"], JailKind::None);
    let w = cmd_call(ToolName::Run, "web-1", "touch x");
    assert!(matches!(
        fx.engine.decide(&p, &w, None, &h),
        Decision::Ask { .. }
    ));
    fx.store.note_change("run1", "a").unwrap();
    fx.store.note_change("run1", "b").unwrap();
    let d = fx.engine.decide(&p, &w, None, &h);
    assert!(is_deny(&d));
    assert!(reason(&d).contains("budget.changes_per_run"));
    // reads still fine
    assert!(is_allow(&fx.engine.decide(
        &p,
        &call(ToolName::Observe, Some("web-1")),
        None,
        &h
    )));
}

#[test]
fn run_ttl_budget_denies_old_runs() {
    use crate::services::ai::store::RunRecord;
    let fx = fixture();
    fx.store
        .start_run(&RunRecord {
            id: "run1".into(),
            client: "c".into(),
            on_behalf_of: "alice".into(),
            policy: "default".into(),
            started: (Utc::now() - chrono::Duration::hours(3)).to_rfc3339(),
            ended: None,
            reason: None,
        })
        .unwrap();
    let h = host("web-1", &["staging"], JailKind::None);
    let d = fx.engine.decide(
        &operate(),
        &call(ToolName::Observe, Some("web-1")),
        None,
        &h,
    );
    assert!(is_deny(&d));
    assert!(reason(&d).contains("budget.run_ttl"));
}

#[test]
fn denials_are_counted_and_trip_the_breaker() {
    let fx = fixture();
    let mut p = operate();
    p.budgets.max_denials_per_min = 3;
    let h = host("web-1", &["staging"], JailKind::None);
    let bad = path_call(ToolName::ReadFile, "web-1", "/etc/shadow");
    for _ in 0..2 {
        assert!(is_deny(&fx.engine.decide(&p, &bad, None, &h)));
    }
    assert!(circuit_breaker(&fx.store, "run1", &p.budgets).is_none());
    assert!(is_deny(&fx.engine.decide(&p, &bad, None, &h)));
    let why = circuit_breaker(&fx.store, "run1", &p.budgets).unwrap();
    assert!(why.contains("denied"), "{why}");
    assert!(circuit_breaker(&fx.store, "other", &p.budgets).is_none());
}

#[test]
fn breaker_off_when_limit_is_zero() {
    let fx = fixture();
    let mut p = operate();
    p.budgets.max_denials_per_min = 0;
    let h = host("web-1", &["staging"], JailKind::None);
    let bad = path_call(ToolName::ReadFile, "web-1", "/etc/shadow");
    for _ in 0..10 {
        fx.engine.decide(&p, &bad, None, &h);
    }
    assert!(circuit_breaker(&fx.store, "run1", &p.budgets).is_none());
}

#[test]
fn probing_out_of_scope_hosts_trips_the_breaker() {
    let fx = fixture();
    let mut p = operate();
    p.budgets.max_denials_per_min = 0;
    let other = host("db-9", &["lab"], JailKind::None);
    for i in 0..PROBE_LIMIT {
        assert!(
            circuit_breaker(&fx.store, "run1", &p.budgets).is_none(),
            "{i}"
        );
        fx.engine
            .decide(&p, &call(ToolName::Observe, Some("db-9")), None, &other);
    }
    let why = circuit_breaker(&fx.store, "run1", &p.budgets).unwrap();
    assert!(why.contains("outside the policy scope"), "{why}");
}
