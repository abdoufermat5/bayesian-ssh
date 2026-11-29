use super::{call, fixture, host, reason, untrusted_host};
use crate::config::AppConfig;
use crate::models::Connection;
use crate::services::ai::policy::scope::{TagTrust, in_scope};
use crate::services::ai::policy::{
    ALL_HOSTS, builtin_profile, connection_facts, host_in_scope, resolve, tags_trusted,
};
use crate::services::ai::types::{
    ApprovalRules, Decision, Enforcement, JailKind, Policy, PolicyEngine, Profile, Scope, ToolName,
};

#[test]
fn missing_default_is_observe_over_every_host() {
    let cfg = AppConfig::default();
    let p = resolve(&cfg, "default").unwrap();
    assert_eq!(p.profile, Profile::Observe);
    assert!(in_scope(&p.scope, "anything", &[], TagTrust::Trusted));
    assert!(!p.read_paths.is_empty());
    assert!(!p.deny_paths.is_empty());
    assert!(!p.deny.is_empty());
    assert_eq!(p.budgets.changes_per_run, 0);
}

#[test]
fn unknown_named_policy_is_an_error() {
    let mut cfg = AppConfig::default();
    cfg.ai.policies.insert("ops".into(), Policy::default());
    let e = resolve(&cfg, "nope").unwrap_err().to_string();
    assert!(e.contains("nope") && e.contains("ops"), "{e}");
}

#[test]
fn explicit_policy_with_empty_scope_means_no_host() {
    let mut cfg = AppConfig::default();
    cfg.ai.policies.insert("default".into(), Policy::default());
    let p = resolve(&cfg, "default").unwrap();
    assert!(!in_scope(
        &p.scope,
        "web-1",
        &["staging".into()],
        TagTrust::Trusted
    ));
}

#[test]
fn resolve_merges_user_policy_over_builtin() {
    let mut cfg = AppConfig::default();
    let user: Policy = serde_json::from_str(
        r#"{"profile":"operate","scope":{"tags":["staging"]},
            "deny_paths":["/srv/secret/**"],"deny":["kill -9 *"],
            "read_paths":["/opt/**"],"budgets":{"calls_per_min":5}}"#,
    )
    .unwrap();
    cfg.ai.policies.insert("ops".into(), user);
    let p = resolve(&cfg, "ops").unwrap();
    assert_eq!(p.profile, Profile::Operate);
    assert_eq!(p.read_paths, vec!["/opt/**".to_string()]);
    assert!(p.deny_paths.contains(&"/srv/secret/**".to_string()));
    assert!(
        p.deny_paths.contains(&"/etc/shadow".to_string()),
        "built-ins stay"
    );
    assert!(p.deny.contains(&"kill -9 *".to_string()));
    assert!(p.deny.contains(&"mkfs *".to_string()));
    assert_eq!(p.budgets.calls_per_min, 5);
}

#[test]
fn resolve_uses_profile_budgets_when_none_set() {
    let mut cfg = AppConfig::default();
    let user: Policy =
        serde_json::from_str(r#"{"profile":"oncall","scope":{"tags":["x"]}}"#).unwrap();
    cfg.ai.policies.insert("oc".into(), user);
    let p = resolve(&cfg, "oc").unwrap();
    assert_eq!(p.budgets.calls_per_min, 60);
    assert_eq!(p.budgets.changes_per_run, 20);
}

#[test]
fn resolve_keeps_user_empty_write_paths_and_approval() {
    let mut cfg = AppConfig::default();
    let user: Policy = serde_json::from_str(
        r#"{"profile":"operate","approval":{"two_person":["prod-db"],"two_person_hosts":["db-*"]},"write_paths":["/etc/nginx/**"]}"#,
    )
    .unwrap();
    cfg.ai.policies.insert("ops".into(), user);
    let p = resolve(&cfg, "ops").unwrap();
    assert_eq!(p.approval.two_person, vec!["prod-db".to_string()]);
    assert_eq!(p.approval.two_person_hosts, vec!["db-*".to_string()]);
    assert_eq!(p.write_paths, vec!["/etc/nginx/**".to_string()]);
}

#[test]
fn host_in_scope_by_tag_name_and_wildcard() {
    let mut conn = Connection::new("web-1".into(), "h".into(), "u".into(), 22);
    conn.tags = vec!["staging".into()];
    let mut p = Policy::default();
    assert!(!host_in_scope(&p, &conn, TagTrust::Trusted));
    p.scope.tags = vec!["staging".into()];
    assert!(host_in_scope(&p, &conn, TagTrust::Trusted));
    p.scope.tags = vec!["prod".into()];
    assert!(!host_in_scope(&p, &conn, TagTrust::Trusted));
    p.scope.hosts = vec!["web-*".into()];
    assert!(host_in_scope(&p, &conn, TagTrust::Trusted));
    p.scope = Scope {
        tags: vec![ALL_HOSTS.into()],
        hosts: vec![],
    };
    assert!(host_in_scope(&p, &conn, TagTrust::Trusted));
}

#[test]
fn source_tags_count_for_scope_only_when_trusted() {
    let fx = fixture();
    let mut p = builtin_profile(Profile::Observe);
    p.scope.tags = vec!["prod".into()];

    let untrusted = untrusted_host("db-1", &["prod"], "aws-prod");
    let d = fx
        .engine
        .decide(&p, &call(ToolName::Observe, Some("db-1")), None, &untrusted);
    assert!(matches!(&d, Decision::Deny { .. }), "{d:?}");
    let why = reason(&d);
    assert!(why.contains("not in this policy's scope"), "{why}");
    assert!(why.contains("ai.trusted_tag_sources"), "{why}");
    assert!(why.contains("aws-prod"), "{why}");

    let trusted = host("db-1", &["prod"], JailKind::None);
    let d = fx
        .engine
        .decide(&p, &call(ToolName::Observe, Some("db-1")), None, &trusted);
    assert!(matches!(&d, Decision::Allow { .. }), "{d:?}");
}

#[test]
fn connection_facts_follow_the_connection_source() {
    let mut conn = Connection::new("web-1".into(), "h".into(), "u".into(), 22);
    conn.tags = vec!["prod".into()];

    let local = connection_facts(&conn, None, &[], Enforcement::default());
    assert!(local.tags_trusted);
    assert_eq!(local.tag_source, None);

    conn.source_id = Some(uuid::Uuid::new_v4());
    let untrusted = connection_facts(&conn, Some("aws-prod"), &[], Enforcement::default());
    assert!(!untrusted.tags_trusted);
    assert_eq!(untrusted.tag_source.as_deref(), Some("aws-prod"));
    assert_eq!(untrusted.tags, vec!["prod".to_string()]);

    let trusted = connection_facts(
        &conn,
        Some("aws-prod"),
        &["aws-prod".to_string()],
        Enforcement::default(),
    );
    assert!(trusted.tags_trusted);
    // A listed source whose name no longer resolves is not trusted.
    assert_eq!(
        tags_trusted(&["aws-prod".to_string()], &conn, None),
        TagTrust::Untrusted
    );
}

#[test]
fn approval_rules_two_person_hosts_default_and_round_trip() {
    let empty: ApprovalRules = serde_json::from_str("{}").unwrap();
    assert!(empty.two_person_hosts.is_empty());

    let rules = ApprovalRules {
        two_person_hosts: vec!["db-*".into()],
        ..ApprovalRules::default()
    };
    let json = serde_json::to_string(&rules).unwrap();
    assert_eq!(serde_json::from_str::<ApprovalRules>(&json).unwrap(), rules);
}
