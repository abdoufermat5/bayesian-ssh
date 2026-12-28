use super::*;

#[test]
fn fences_use_tag_that_differs_between_two_calls() {
    use crate::services::ai::mcp::server::to_result;

    let val = json!({
        "host": "web-1",
        "exit_code": 0,
        "timed_out": false,
        "truncated": false,
        "duration_ms": 100,
        "jailed": true,
        "untrusted_output": "hello world\n",
        "untrusted_stderr": "",
        "redactions": [],
        "notice": "notice",
    });

    let r1 = to_result("run_readonly", Ok(val.clone()));
    let r2 = to_result("run_readonly", Ok(val));

    let t1 = &r1.content[0].as_text().unwrap().text;
    let t2 = &r2.content[0].as_text().unwrap().text;

    let extract_tag = |text: &str| -> String {
        let line = text
            .lines()
            .find(|l| l.contains("┌ output from"))
            .expect("fence header");
        line.rsplit('·')
            .next()
            .expect("tag part")
            .trim()
            .to_string()
    };

    let tag1 = extract_tag(t1);
    let tag2 = extract_tag(t2);

    assert_eq!(tag1.len(), 4);
    assert_eq!(tag2.len(), 4);
    assert!(tag1.chars().all(|c| c.is_ascii_hexdigit()));
    assert!(tag2.chars().all(|c| c.is_ascii_hexdigit()));
    assert_ne!(tag1, tag2, "fence tags must differ between calls");

    assert!(t1.contains(&format!("└ end {tag1}")));
    assert!(t2.contains(&format!("└ end {tag2}")));
}

#[test]
fn denial_and_errors_name_next_step_and_nothing_ran() {
    use crate::services::ai::mcp::context::ToolError;
    use crate::services::ai::mcp::server::to_result;

    // Denied read-only command attempting write
    let err = ToolError::Denied("touch writes, and run_readonly only reads".into());
    let r = to_result("run_readonly", Err(err));
    assert_eq!(r.is_error, Some(true));
    let t = &r.content[0].as_text().unwrap().text;
    assert!(!t.contains("{\""));
    assert!(t.contains("Denied by bssh: touch writes, and run_readonly only reads. Nothing ran."));
    assert!(t.contains("Tell the user what you tried."));

    // Denied budget
    let err = ToolError::Denied("call budget exceeded (60 calls per minute)".into());
    let r = to_result("status", Err(err));
    let t = &r.content[0].as_text().unwrap().text;
    assert!(!t.contains("{\""));
    assert!(t.contains("Nothing ran."));
    assert!(t.contains("Wait before retrying, or check status for remaining budgets."));

    // Invalid unknown host
    let err = ToolError::Invalid(
        "unknown host 'nope' (use list_hosts to see the hosts you can reach)".into(),
    );
    let r = to_result("host_info", Err(err));
    let t = &r.content[0].as_text().unwrap().text;
    assert!(!t.contains("{\""));
    assert!(t.contains("Invalid request: unknown host 'nope' (use list_hosts to see the hosts you can reach). Nothing ran."));
    assert!(t.contains("Use list_hosts to see the hosts you can reach."));

    // Failed host connect
    let err = ToolError::Failed("connection to web-1 timed out".into());
    let r = to_result("run_readonly", Err(err));
    let t = &r.content[0].as_text().unwrap().text;
    assert!(!t.contains("{\""));
    assert!(t.contains("Failed: connection to web-1 timed out. Nothing ran."));
    assert!(t.contains(
        "The operation timed out. Check host connectivity or retry with narrower scope."
    ));
}

#[test]
fn denial_hints_route_by_cause() {
    use crate::services::ai::mcp::server::render_tool_error;

    // Observe profile: never suggest propose_change or request_access.
    let text = render_tool_error(
        "service",
        &ToolError::Denied("profile.observe: the observe profile cannot change anything".into()),
    );
    let hint = text.rsplit('\n').next().unwrap();
    assert!(hint.contains("read-only (observe profile)"), "{hint}");
    assert!(hint.contains("bssh ai policy list"), "{hint}");
    assert!(!hint.contains("propose_change"), "{hint}");
    assert!(!hint.contains("request_access"), "{hint}");

    // A paused run is not a stopped one: the user resumes it, no restart.
    let text = render_tool_error(
        "run",
        &ToolError::Denied(
            "paused by the circuit breaker after 5 denials in a minute; the user can resume it \
             with `bssh ai resume 12345678` or in the desktop app"
                .into(),
        ),
    );
    let hint = text.rsplit('\n').next().unwrap();
    assert!(hint.contains("paused"), "{hint}");
    assert!(hint.contains("bssh ai resume"), "{hint}");
    assert!(hint.contains("Do not retry"), "{hint}");

    // Unknown host points at list_hosts only.
    let text = render_tool_error("host_info", &ToolError::Invalid("unknown host 'x'".into()));
    let hint = text.rsplit('\n').next().unwrap();
    assert_eq!(hint, "Use list_hosts to see the hosts you can reach.");

    // A read the host cannot enforce is about reads, not changes.
    let text = render_tool_error(
        "run_readonly",
        &ToolError::Denied(
            "analyzer: not provably read-only, and the host has no read-only jail to stop writes"
                .into(),
        ),
    );
    let hint = text.rsplit('\n').next().unwrap();
    assert!(hint.contains("read-only jail or approval"), "{hint}");
    assert!(!hint.contains("propose_change"), "{hint}");
    assert!(!hint.contains("change something"), "{hint}");

    // Expired approval names the wait and where to approve.
    let text = render_tool_error(
        "run",
        &ToolError::Denied("approval request expired: nobody approved within 300 s".into()),
    );
    assert!(text.contains("Nobody approved within 300 s."), "{text}");
    assert!(text.contains("`bssh ai watch`"), "{text}");

    // An explicitly stopped run is final.
    let text = render_tool_error(
        "run",
        &ToolError::Denied(
            "this run was stopped; ask the user to start a new agent session".into(),
        ),
    );
    let hint = text.rsplit('\n').next().unwrap();
    assert!(hint.contains("start a new agent session"), "{hint}");

    // A failed parse after the command ran must not claim nothing ran.
    let text = render_tool_error(
        "observe",
        &ToolError::FailedAfterRun(
            "could not read disk output from web-1 (exit 1): bad output".into(),
        ),
    );
    assert!(!text.contains("Nothing ran"), "{text}");
    assert!(text.contains("Failed after running:"), "{text}");
    assert!(text.contains("The command ran"), "{text}");
}

#[test]
fn server_instructions_name_policy_profile_and_approval_route() {
    use rmcp::ServerHandler;

    let k = std_kit();
    let text = crate::services::ai::mcp::server::build_server(k.ctx.clone())
        .get_info()
        .instructions
        .expect("instructions");
    assert!(text.contains("policy 'default'"), "{text}");
    assert!(text.contains("observe profile"), "{text}");
    assert!(text.contains("propose_change, apply_change"), "{text}");
    assert!(text.contains("bssh ai watch"), "{text}");
    assert!(text.contains("desktop app"), "{text}");

    let mut p = policy();
    p.profile = Profile::Operate;
    let k = kit(p, allow_all(), hosts());
    let text = crate::services::ai::mcp::server::build_server(k.ctx.clone())
        .get_info()
        .instructions
        .expect("instructions");
    assert!(
        text.contains("policy 'default' with the operate profile"),
        "{text}"
    );
    assert!(!text.contains("It is read-only"), "{text}");
}

#[test]
fn describe_request_has_plain_words_8_char_ids_and_effects() {
    use crate::services::ai::analyzer::ShellAnalyzer;
    use crate::services::ai::mcp::server::describe_request;
    use crate::services::ai::types::Analyzer;

    // 1. Call
    let a = ShellAnalyzer.analyze("systemctl restart nginx");
    let call_req = ApprovalRequest {
        request_id: "12345678-aaaa-bbbb".into(),
        run_id: "r".into(),
        client: "opencode 2.1.2".into(),
        tier: Tier::InClient,
        subject: ApprovalSubject::Call {
            call: ToolCall {
                run_id: "r".into(),
                call_id: "c".into(),
                tool: ToolName::Run,
                host: Some("web-1".into()),
                command: Some("systemctl restart nginx".into()),
                path: None,
                args: json!({}),
            },
            analysis: Some(a),
        },
        created_at: String::new(),
        expires_at: String::new(),
        reason: String::new(),
    };
    let text = describe_request(&call_req);
    assert!(!text.contains("Run on web-1"), "no Debug variant");
    assert!(text.contains("run on web-1: systemctl restart nginx"));
    assert!(text.contains("restarts nginx"));

    // 2. Plan
    let plan = ChangePlan {
        change_id: "change-696de2f2".into(),
        run_id: "r".into(),
        title: "Free 228 MB on web-1".into(),
        reason: "disk at 93%".into(),
        steps: vec![Step {
            id: "step-1".into(),
            host: Some("web-1".into()),
            action: StepAction::Run {
                command: "mkdir -p /var/tmp/archive".into(),
            },
        }],
        verify: vec![],
        rollback: vec![],
    };
    let plan_req = ApprovalRequest {
        request_id: "440947ca-9999-8888".into(),
        run_id: "r".into(),
        client: "Claude Code".into(),
        tier: Tier::InClient,
        subject: ApprovalSubject::Plan {
            plan,
            plan_hash: "696de2f2cafe12345678".into(),
            analyses: vec![None],
        },
        created_at: String::new(),
        expires_at: String::new(),
        reason: String::new(),
    };
    let text = describe_request(&plan_req);
    assert!(text.contains("change plan 'Free 228 MB on web-1' (1 step, hash 696de2f2)"));
    assert!(text.contains("creates 1 directory · deletes nothing · sudo no"));
    assert!(text.contains("the agent says: disk at 93%"));
    assert!(!text.contains("696de2f2cafe12345678"));

    // 3. Access
    let access_req = ApprovalRequest {
        request_id: "99887766".into(),
        run_id: "r".into(),
        client: "opencode".into(),
        tier: Tier::InClient,
        subject: ApprovalSubject::Access {
            scope: Scope {
                tags: vec!["prod".into(), "web".into()],
                hosts: vec!["web-1".into()],
            },
            reason: "need to inspect nginx logs".into(),
            duration: "30m".into(),
        },
        created_at: String::new(),
        expires_at: String::new(),
        reason: String::new(),
    };
    let text = describe_request(&access_req);
    assert!(!text.contains("[\"prod\", \"web\"]"), "no Debug slice");
    assert!(text.contains("wider access to tags prod, web · hosts web-1 for 30m"));
    assert!(text.contains("the agent says: need to inspect nginx logs"));
}
