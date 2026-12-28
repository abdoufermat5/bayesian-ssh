use super::*;
use crate::services::ai::types::SimpleCommand;
use std::collections::BTreeSet;
use std::sync::Mutex;

fn simple(program: &str, args: &[&str]) -> SimpleCommand {
    SimpleCommand {
        program: program.to_string(),
        args: args.iter().map(|arg| arg.to_string()).collect(),
        wrappers: Vec::new(),
        writes_to: Vec::new(),
        reads_from: Vec::new(),
        glob_args: Vec::new(),
        cwd: None,
        tags: BTreeSet::new(),
        rule: None,
    }
}

fn tags(items: &[RiskTag]) -> BTreeSet<RiskTag> {
    items.iter().copied().collect()
}

fn empty_analysis() -> Analysis {
    Analysis {
        commands: Vec::new(),
        tags: BTreeSet::new(),
        unknown_reason: None,
    }
}

#[test]
fn command_string_uses_one_argument_verbatim() {
    let parts = vec!["echo 'a  b'".to_string()];
    assert_eq!(command_string(&parts), "echo 'a  b'");
}

#[test]
fn command_string_joins_several_arguments() {
    let parts = vec!["ls".to_string(), "-la".to_string(), "/tmp".to_string()];
    assert_eq!(command_string(&parts), "ls -la /tmp");
}

#[test]
fn command_string_handles_an_empty_list() {
    assert_eq!(command_string(&[]), "");
}

#[test]
fn render_minimal_analysis() {
    let text = render_explain(
        &Style::plain(),
        &empty_analysis(),
        &PolicySection::Unavailable {
            error: "policy::resolve: not implemented yet",
        },
    );
    assert!(text.contains("[unavailable]  policy unavailable"));
    assert!(text.contains("policy::resolve: not implemented yet"));
    assert!(text.contains("The analyzer could not parse the command"));
}

#[test]
fn render_unknown_reason_line() {
    let mut analysis = empty_analysis();
    analysis.tags = tags(&[RiskTag::Unknown]);
    analysis.unknown_reason = Some("contains eval".to_string());
    let text = render_explain(
        &Style::plain(),
        &analysis,
        &PolicySection::Unavailable { error: "e" },
    );
    assert!(text.contains("The analyzer could not parse the command: contains eval"));
}

#[test]
fn render_full_report_aligns_columns() {
    let mut rm = simple("rm", &["-rf", "/var/www/releases/2026-08-14"]);
    rm.wrappers = vec!["sudo".to_string()];
    rm.tags = tags(&[RiskTag::Destructive, RiskTag::Privilege]);
    rm.rule = Some("rm".to_string());

    let mut reload = simple("systemctl", &["reload", "nginx"]);
    reload.tags = tags(&[RiskTag::ServiceChange]);
    reload.rule = Some("systemctl".to_string());

    let analysis = Analysis {
        commands: vec![rm, reload],
        tags: tags(&[
            RiskTag::Destructive,
            RiskTag::Privilege,
            RiskTag::ServiceChange,
        ]),
        unknown_reason: None,
    };
    let decision = Decision::Ask {
        tier: Tier::OutOfBand,
        reason: "Changes the host, and the default policy asks for every change.".to_string(),
    };
    let host_tags = vec!["staging".to_string()];
    let text = render_explain(
        &Style::plain(),
        &analysis,
        &PolicySection::Resolved {
            name: "default",
            host: Some("web-1"),
            host_tags: &host_tags,
            decision: &decision,
        },
    );
    assert!(text.contains("[ask]  a person approves it, outside the agent"));
    assert!(text.contains("web-1 (staging) · policy default"));
    assert!(text.contains("Changes the host, and the default policy asks for every change."));
    assert!(text.contains("1  sudo rm -rf /var/www/"));
    assert!(text.contains("deletes"));
    assert!(text.contains("destructive · privilege"));
    assert!(text.contains("rule rm"));
    assert!(text.contains("2  systemctl reload nginx"));
    assert!(text.contains("reloads"));
    assert!(text.contains("service"));
    assert!(text.contains("rule systemctl"));
}

#[test]
fn render_colored_has_ansi_escapes() {
    let mut rm = simple("rm", &["-rf", "/var/www"]);
    rm.wrappers = vec!["sudo".to_string()];
    rm.tags = tags(&[RiskTag::Destructive]);
    let analysis = Analysis {
        commands: vec![rm],
        tags: tags(&[RiskTag::Destructive]),
        unknown_reason: None,
    };
    let decision = Decision::Ask {
        tier: Tier::OutOfBand,
        reason: "changes host".to_string(),
    };
    let style = Style {
        color: true,
        unicode: true,
    };
    let text = render_explain(
        &style,
        &analysis,
        &PolicySection::Resolved {
            name: "default",
            host: Some("web-1"),
            host_tags: &[],
            decision: &decision,
        },
    );
    assert!(text.contains("\x1b[33m◆ ask\x1b[0m"));
    assert!(text.contains("\x1b[90mchanges host\x1b[0m"));
}

#[test]
fn render_verdict_sentences_for_each_case() {
    let style = Style::plain();
    let analysis = empty_analysis();

    // Allow
    let allow_dec = Decision::Allow {
        reason: "read".into(),
    };
    let text = render_explain(
        &style,
        &analysis,
        &PolicySection::Resolved {
            name: "default",
            host: None,
            host_tags: &[],
            decision: &allow_dec,
        },
    );
    assert!(text.contains("[allow]  runs without asking"));

    // Deny
    let deny_dec = Decision::Deny {
        reason: "forbidden".into(),
    };
    let text = render_explain(
        &style,
        &analysis,
        &PolicySection::Resolved {
            name: "default",
            host: None,
            host_tags: &[],
            decision: &deny_dec,
        },
    );
    assert!(text.contains("[deny]  nobody is asked"));

    // Ask in-client
    let ask_client = Decision::Ask {
        tier: Tier::InClient,
        reason: "r".into(),
    };
    let text = render_explain(
        &style,
        &analysis,
        &PolicySection::Resolved {
            name: "default",
            host: None,
            host_tags: &[],
            decision: &ask_client,
        },
    );
    assert!(text.contains("[ask]  a person approves it, in the client"));

    // Ask two-person
    let ask_2p = Decision::Ask {
        tier: Tier::TwoPerson,
        reason: "r".into(),
    };
    let text = render_explain(
        &style,
        &analysis,
        &PolicySection::Resolved {
            name: "default",
            host: None,
            host_tags: &[],
            decision: &ask_2p,
        },
    );
    assert!(text.contains("[ask]  two people approve it, outside the agent"));
}

#[test]
fn render_omits_rule_when_none() {
    let mut analysis = empty_analysis();
    analysis.commands.push(simple("ls", &[]));
    let text = render_explain(
        &Style::plain(),
        &analysis,
        &PolicySection::Unavailable { error: "e" },
    );
    assert!(text.contains("1  ls"));
    assert!(!text.contains("rule"));
}

#[test]
fn render_host_without_tags() {
    let decision = Decision::Allow {
        reason: "read-only".to_string(),
    };
    let text = render_explain(
        &Style::plain(),
        &empty_analysis(),
        &PolicySection::Resolved {
            name: "default",
            host: Some("web-1"),
            host_tags: &[],
            decision: &decision,
        },
    );
    assert!(text.contains("web-1 · policy default"));
    assert!(text.contains("[allow]  runs without asking"));
}

#[test]
fn render_numbers_every_command() {
    let mut analysis = empty_analysis();
    for program in ["a", "b", "c"] {
        analysis.commands.push(simple(program, &[]));
    }
    let text = render_explain(
        &Style::plain(),
        &analysis,
        &PolicySection::Unavailable { error: "e" },
    );
    assert!(text.contains("1  a"));
    assert!(text.contains("2  b"));
    assert!(text.contains("3  c"));
}

#[test]
fn explain_report_uses_the_injected_analyzer() {
    let analysis = Analysis {
        commands: vec![SimpleCommand {
            tags: tags(&[RiskTag::Read]),
            ..simple("ls", &["-la"])
        }],
        tags: tags(&[RiskTag::Read]),
        unknown_reason: None,
    };
    let analyzer = RecordingAnalyzer {
        seen: Mutex::new(Vec::new()),
        analysis,
    };
    let (got, text) = explain_report(
        &Style::plain(),
        &analyzer,
        ExplainRequest {
            command: "ls -la",
            policy_name: "default",
            host: Some("db-1"),
            host_tags: &[],
        },
        |_| {
            Ok(Decision::Allow {
                reason: "read".to_string(),
            })
        },
    );
    assert_eq!(got.commands[0].program, "ls");
    assert!(text.contains("[allow]  runs without asking"));
    assert!(text.contains("db-1 · policy default"));
    assert!(text.contains("1  ls -la"));
    assert_eq!(analyzer.seen.lock().unwrap().as_slice(), ["ls -la"]);
}

#[test]
fn explain_says_when_a_scope_tag_was_ignored() {
    use crate::models::Connection;
    use crate::services::ai::types::{Policy, Profile};

    let dir = tempfile::tempdir().unwrap();
    let mut config = AppConfig {
        database_path: dir.path().join("history.db"),
        ..AppConfig::default()
    };
    let mut p = Policy {
        profile: Profile::Operate,
        ..Policy::default()
    };
    p.scope.tags = vec!["prod".into()];
    config.ai.policies.insert("ops".into(), p.clone());

    let mut conn = Connection::new("db-1".into(), "h".into(), "u".into(), 22);
    conn.tags = vec!["prod".into()];
    conn.source_id = Some(uuid::Uuid::new_v4());
    let facts = policy::connection_facts(
        &conn,
        Some("aws-prod"),
        &config.ai.trusted_tag_sources,
        Enforcement::default(),
    );
    assert!(!facts.tags_trusted);

    let (_, text) = explain_report(
        &Style::plain(),
        &ShellAnalyzer::new(),
        ExplainRequest {
            command: "ls",
            policy_name: "ops",
            host: Some("db-1"),
            host_tags: &facts.tags,
        },
        |analysis| {
            let engine = DefaultPolicyEngine::new(Arc::new(AiStore::open(&config)?));
            let call = tool_call("ls", &facts, analysis);
            Ok(engine.decide(&p, &call, Some(analysis), &facts))
        },
    );
    assert!(text.contains("nobody is asked"), "{text}");
    assert!(text.contains("ai.trusted_tag_sources"), "{text}");
    assert!(text.contains("aws-prod"), "{text}");
}

#[test]
fn explain_report_turns_decision_errors_into_unavailable() {
    let (_, text) = explain_report(
        &Style::plain(),
        &ShellAnalyzer::new(),
        ExplainRequest {
            command: "ls",
            policy_name: "default",
            host: None,
            host_tags: &[],
        },
        |_| anyhow::bail!("store locked"),
    );
    assert!(text.contains("[unavailable]  policy unavailable"));
    assert!(text.contains("store locked"));
}
#[test]
fn tool_call_marks_read_only_commands() {
    let analysis = Analysis {
        commands: vec![simple("cat", &["/etc/hosts"])],
        tags: tags(&[RiskTag::Read]),
        unknown_reason: None,
    };
    let call = tool_call("cat /etc/hosts", &HostFacts::default(), &analysis);
    assert_eq!(call.tool, ToolName::RunReadonly);
    assert_eq!(call.run_id, "explain");
    assert_eq!(call.call_id, "explain-1");
    assert_eq!(call.host, None);
    assert_eq!(call.command.as_deref(), Some("cat /etc/hosts"));
    assert_eq!(call.path, None);
    assert_eq!(call.args, serde_json::Value::Null);
}

#[test]
fn tool_call_marks_changes_as_run() {
    let analysis = Analysis {
        commands: vec![simple("rm", &["-rf", "/tmp/x"])],
        tags: tags(&[RiskTag::Destructive]),
        unknown_reason: None,
    };
    let host = HostFacts {
        name: "web-1".to_string(),
        ..HostFacts::default()
    };
    let call = tool_call("rm -rf /tmp/x", &host, &analysis);
    assert_eq!(call.tool, ToolName::Run);
    assert_eq!(call.host.as_deref(), Some("web-1"));
}

#[test]
fn tool_call_treats_unknown_analysis_as_run() {
    let analysis = Analysis {
        commands: Vec::new(),
        tags: tags(&[RiskTag::Unknown]),
        unknown_reason: Some("eval".to_string()),
    };
    let call = tool_call("eval $x", &HostFacts::default(), &analysis);
    assert_eq!(call.tool, ToolName::Run);
}

#[test]
fn json_output_round_trips() {
    let analysis = Analysis {
        commands: vec![simple("ls", &["-la"])],
        tags: tags(&[RiskTag::Read]),
        unknown_reason: Some("test".to_string()),
    };
    let json = serde_json::to_string_pretty(&analysis).unwrap();
    let back: Analysis = serde_json::from_str(&json).unwrap();
    assert_eq!(back, analysis);
}

struct RecordingAnalyzer {
    seen: Mutex<Vec<String>>,
    analysis: Analysis,
}

impl Analyzer for RecordingAnalyzer {
    fn analyze(&self, command: &str) -> Analysis {
        self.seen.lock().unwrap().push(command.to_string());
        self.analysis.clone()
    }
}
