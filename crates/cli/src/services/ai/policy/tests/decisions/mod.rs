mod budgets;
mod grants;
mod resolve_scope;
mod table_read;
mod table_write;
mod tiers;

use crate::services::ai::policy::{DefaultPolicyEngine, builtin_profile};
use crate::services::ai::store::AiStore;
use crate::services::ai::types::{
    Analysis, Decision, Enforcement, HostFacts, JailKind, Policy, PolicyEngine, Profile, RiskTag,
    SimpleCommand, Tier, ToolCall, ToolName,
};
use std::collections::BTreeSet;
use std::sync::Arc;

struct Fixture {
    _tmp: tempfile::TempDir,
    store: Arc<AiStore>,
    engine: DefaultPolicyEngine,
}

fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let store = Arc::new(AiStore::open_in(tmp.path()).unwrap());
    Fixture {
        engine: DefaultPolicyEngine::new(store.clone()),
        store,
        _tmp: tmp,
    }
}

fn operate() -> Policy {
    let mut p = builtin_profile(Profile::Operate);
    p.scope.tags = vec!["staging".into(), "prod".into()];
    p
}

fn host(name: &str, tags: &[&str], jail: JailKind) -> HostFacts {
    HostFacts {
        name: name.into(),
        tags: tags.iter().map(|s| s.to_string()).collect(),
        tags_trusted: true,
        tag_source: None,
        enforcement: Enforcement {
            jail,
            ..Default::default()
        },
        ..HostFacts::default()
    }
}

/// The same host, but its tags come from a source `ai.trusted_tag_sources` doesn't name.
fn untrusted_host(name: &str, tags: &[&str], source: &str) -> HostFacts {
    HostFacts {
        tags_trusted: false,
        tag_source: Some(source.into()),
        ..host(name, tags, JailKind::None)
    }
}

/// The same host, but it trusts the bssh CA and has the `bssh-agent` user.
fn host_trusting_ca(name: &str, tags: &[&str], jail: JailKind) -> HostFacts {
    HostFacts {
        enforcement: Enforcement {
            jail,
            certificates: true,
            agent_user: true,
        },
        ..host(name, tags, jail)
    }
}

fn call(tool: ToolName, host: Option<&str>) -> ToolCall {
    ToolCall {
        run_id: "run1".into(),
        call_id: "c1".into(),
        tool,
        host: host.map(String::from),
        command: None,
        path: None,
        args: serde_json::Value::Null,
    }
}

fn cmd_call(tool: ToolName, h: &str, command: &str) -> ToolCall {
    ToolCall {
        command: Some(command.into()),
        ..call(tool, Some(h))
    }
}

fn path_call(tool: ToolName, h: &str, path: &str) -> ToolCall {
    ToolCall {
        path: Some(path.into()),
        ..call(tool, Some(h))
    }
}

fn analysis(program: &str, args: &[&str], tags: &[RiskTag]) -> Analysis {
    let tags: BTreeSet<RiskTag> = tags.iter().copied().collect();
    Analysis {
        commands: vec![SimpleCommand {
            program: program.into(),
            args: args.iter().map(|s| s.to_string()).collect(),
            wrappers: vec![],
            writes_to: vec![],
            reads_from: vec![],
            glob_args: vec![],
            cwd: None,
            tags: tags.clone(),
            rule: None,
        }],
        tags,
        unknown_reason: None,
    }
}

fn unknown_analysis() -> Analysis {
    Analysis {
        commands: vec![],
        tags: [RiskTag::Unknown].into_iter().collect(),
        unknown_reason: Some("eval".into()),
    }
}

fn is_allow(d: &Decision) -> bool {
    matches!(d, Decision::Allow { .. })
}
fn is_deny(d: &Decision) -> bool {
    matches!(d, Decision::Deny { .. })
}
pub(super) fn reason(d: &Decision) -> &str {
    match d {
        Decision::Allow { reason } | Decision::Deny { reason } => reason,
        Decision::Ask { reason, .. } => reason,
    }
}
fn tier(d: &Decision) -> Tier {
    match d {
        Decision::Ask { tier, .. } => *tier,
        other => panic!("expected ask, got {other:?}"),
    }
}

// (label, policy, call, analysis, host, expected: 'A' allow, 'K' ask, 'D' deny, rule fragment)
type Case = (
    &'static str,
    Policy,
    ToolCall,
    Option<Analysis>,
    HostFacts,
    char,
    &'static str,
);

// ---- decision table

#[test]
fn decision_table() {
    let mut cases = table_read::cases();
    cases.extend(table_write::cases());

    // One store for all cases; each case gets its own run id so counters don't mix.
    let fx = fixture();
    for (n, (label, policy, mut c, a, h, want, frag)) in cases.into_iter().enumerate() {
        c.run_id = format!("case-{n}");
        let d = fx.engine.decide(&policy, &c, a.as_ref(), &h);
        let got = match d {
            Decision::Allow { .. } => 'A',
            Decision::Ask { .. } => 'K',
            Decision::Deny { .. } => 'D',
        };
        assert_eq!(got, want, "case '{label}': got {d:?}");
        assert!(
            reason(&d).contains(frag),
            "case '{label}': reason '{}' should name rule '{frag}'",
            reason(&d)
        );
    }
}
