use super::{
    analysis, call, cmd_call, fixture, host, host_trusting_ca, is_allow, operate, path_call,
    reason, tier, unknown_analysis, untrusted_host,
};
use crate::services::ai::types::{
    Decision, JailKind, PolicyEngine, RiskTag, Scope, Tier, ToolName,
};

#[test]
fn a_jail_auto_allows_only_when_it_enforces_deny_paths() {
    let fx = fixture();
    let login = host("web-1", &["staging"], JailKind::Landlock);
    let agent = host_trusting_ca("web-1", &["staging"], JailKind::Landlock);
    let bwrap = host("web-1", &["staging"], JailKind::Bubblewrap);
    let bwrap_agent = host_trusting_ca("web-1", &["staging"], JailKind::Bubblewrap);
    let c = cmd_call(ToolName::RunReadonly, "web-1", "rm x");
    let wr = analysis("rm", &["x"], &[RiskTag::Destructive]);

    // As the login user, Landlock can't mask deny_paths and bubblewrap only masks literal
    // ones: the analyzer decides.
    for h in [&login, &bwrap] {
        let d = fx.engine.decide(&operate(), &c, Some(&wr), h);
        assert!(matches!(d, Decision::Ask { .. }), "{h:?}: {d:?}");
        assert!(
            reason(&d).contains("cannot enforce deny_paths"),
            "{}",
            reason(&d)
        );
    }
    // The low-privilege agent principal does provide it, with either jail.
    for h in [&agent, &bwrap_agent] {
        let d = fx.engine.decide(&operate(), &c, Some(&wr), h);
        assert!(is_allow(&d), "{h:?}: {d:?}");
        assert!(reason(&d).starts_with("jail:"), "{}", reason(&d));
    }
    // A provably read-only command still runs under the login-user Landlock jail.
    let ro = analysis("cat", &["/etc/hosts"], &[RiskTag::Read]);
    let d = fx.engine.decide(&operate(), &c, Some(&ro), &login);
    assert!(is_allow(&d), "{d:?}");
    assert!(reason(&d).starts_with("analyzer:"), "{}", reason(&d));
}

#[test]
fn tier_two_person_for_critical_tags() {
    let fx = fixture();
    let mut p = operate();
    p.approval.two_person = vec!["prod-db".into()];
    p.scope.tags.push("prod-db".into());
    let h = host("db-1", &["prod-db", "prod"], JailKind::None);
    let d = fx
        .engine
        .decide(&p, &cmd_call(ToolName::Run, "db-1", "ls"), None, &h);
    assert_eq!(tier(&d), Tier::TwoPerson);
}

#[test]
fn tier_two_person_beats_in_client() {
    let fx = fixture();
    let mut p = operate();
    p.approval.two_person = vec!["prod".into()];
    p.approval.in_client = vec!["prod".into()];
    let h = host("web-1", &["prod"], JailKind::None);
    let a = analysis("systemctl", &["reload", "nginx"], &[RiskTag::ServiceChange]);
    let d = fx
        .engine
        .decide(&p, &cmd_call(ToolName::Run, "web-1", "x"), Some(&a), &h);
    assert_eq!(tier(&d), Tier::TwoPerson);
}

#[test]
fn tier_in_client_for_low_risk_on_listed_tag() {
    let fx = fixture();
    let mut p = operate();
    p.approval.in_client = vec!["staging".into()];
    let h = host("web-1", &["staging"], JailKind::None);
    let a = analysis("systemctl", &["reload", "nginx"], &[RiskTag::ServiceChange]);
    let d = fx
        .engine
        .decide(&p, &cmd_call(ToolName::Run, "web-1", "x"), Some(&a), &h);
    assert_eq!(tier(&d), Tier::InClient);
}

#[test]
fn tier_in_client_not_for_risky_tags() {
    for risky in [
        RiskTag::Destructive,
        RiskTag::Privilege,
        RiskTag::Network,
        RiskTag::ExfilRisk,
        RiskTag::Unknown,
    ] {
        let fx = fixture();
        let mut p = operate();
        p.approval.in_client = vec!["staging".into()];
        let h = host("web-1", &["staging"], JailKind::None);
        let a = analysis("x", &[], &[RiskTag::Write, risky]);
        let d = fx
            .engine
            .decide(&p, &cmd_call(ToolName::Run, "web-1", "x"), Some(&a), &h);
        assert_eq!(tier(&d), Tier::OutOfBand, "{risky:?}");
    }
}

#[test]
fn tier_in_client_not_for_unanalyzed_run_or_unknown_reason() {
    let fx = fixture();
    let mut p = operate();
    p.approval.in_client = vec!["staging".into()];
    let h = host("web-1", &["staging"], JailKind::None);
    let d = fx
        .engine
        .decide(&p, &cmd_call(ToolName::Run, "web-1", "x"), None, &h);
    assert_eq!(tier(&d), Tier::OutOfBand);
    let d = fx.engine.decide(
        &p,
        &cmd_call(ToolName::Run, "web-1", "x"),
        Some(&unknown_analysis()),
        &h,
    );
    assert_eq!(tier(&d), Tier::OutOfBand);
}

#[test]
fn tier_in_client_for_edit_file_and_service_on_listed_tag() {
    let fx = fixture();
    let mut p = operate();
    p.approval.in_client = vec!["staging".into()];
    let h = host("web-1", &["staging"], JailKind::None);
    let d = fx.engine.decide(
        &p,
        &path_call(ToolName::EditFile, "web-1", "/etc/nginx/a"),
        None,
        &h,
    );
    assert_eq!(tier(&d), Tier::InClient);
    let d = fx
        .engine
        .decide(&p, &call(ToolName::Service, Some("web-1")), None, &h);
    assert_eq!(tier(&d), Tier::InClient);
}

#[test]
fn tier_in_client_never_for_untagged_prod() {
    let fx = fixture();
    let mut p = operate();
    p.approval.in_client = vec!["staging".into()];
    let h = host("web-9", &["prod"], JailKind::None);
    let d = fx.engine.decide(
        &p,
        &path_call(ToolName::EditFile, "web-9", "/etc/nginx/a"),
        None,
        &h,
    );
    assert_eq!(tier(&d), Tier::OutOfBand);
}

#[test]
fn untrusted_tags_do_not_allow_in_client_approval() {
    let fx = fixture();
    let mut p = operate();
    // The host is in scope by name: only the in-client tag is at issue.
    p.scope = Scope {
        tags: Vec::new(),
        hosts: vec!["web-*".into()],
    };
    p.approval.in_client = vec!["staging".into()];

    let untrusted = untrusted_host("web-1", &["staging"], "aws-prod");
    let d = fx.engine.decide(
        &p,
        &path_call(ToolName::EditFile, "web-1", "/etc/nginx/a"),
        None,
        &untrusted,
    );
    assert_eq!(tier(&d), Tier::OutOfBand);
    let why = reason(&d);
    assert!(why.contains("ai.trusted_tag_sources"), "{why}");
    assert!(why.contains("aws-prod"), "{why}");

    let trusted = host("web-1", &["staging"], JailKind::None);
    let d = fx.engine.decide(
        &p,
        &path_call(ToolName::EditFile, "web-1", "/etc/nginx/a"),
        None,
        &trusted,
    );
    assert_eq!(tier(&d), Tier::InClient);
}

#[test]
fn two_person_applies_from_untrusted_tags() {
    let fx = fixture();
    let mut p = operate();
    p.scope = Scope {
        tags: Vec::new(),
        hosts: vec!["db-*".into()],
    };
    p.approval.two_person = vec!["prod-db".into()];
    // A tag from a source nobody listed must still tighten the decision.
    let h = untrusted_host("db-1", &["prod-db"], "aws-prod");
    let d = fx
        .engine
        .decide(&p, &cmd_call(ToolName::Run, "db-1", "ls"), None, &h);
    assert_eq!(tier(&d), Tier::TwoPerson);
}

#[test]
fn two_person_hosts_glob_needs_no_tag() {
    let fx = fixture();
    let mut p = operate();
    p.scope = Scope {
        tags: Vec::new(),
        hosts: vec!["db-*".into(), "web-*".into()],
    };
    p.approval.two_person_hosts = vec!["db-*".into()];
    let h = host("db-1", &[], JailKind::None);
    let d = fx
        .engine
        .decide(&p, &cmd_call(ToolName::Run, "db-1", "ls"), None, &h);
    assert_eq!(tier(&d), Tier::TwoPerson);

    // A host outside the glob keeps the default tier.
    let h = host("web-1", &[], JailKind::None);
    let d = fx
        .engine
        .decide(&p, &cmd_call(ToolName::Run, "web-1", "ls"), None, &h);
    assert_eq!(tier(&d), Tier::OutOfBand);
}

#[test]
fn tier_follows_configured_default() {
    let fx = fixture();
    let mut p = operate();
    p.approval.default = Tier::TwoPerson;
    let h = host("web-1", &["staging"], JailKind::None);
    let d = fx
        .engine
        .decide(&p, &cmd_call(ToolName::Run, "web-1", "x"), None, &h);
    assert_eq!(tier(&d), Tier::TwoPerson);
}
