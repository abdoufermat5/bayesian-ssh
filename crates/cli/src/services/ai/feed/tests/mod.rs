use super::*;
use crate::services::ai::types::{
    AiEvent, ApprovalOutcome, ApprovalRequest, ApprovalSubject, Decision, Tier, ToolCall, ToolName,
};
use crate::services::ai::types::{
    Analysis, ChangePlan, Redaction, RiskTag, SimpleCommand, Step, StepAction,
};
use crate::services::ai::ui::{self, Style};
use chrono::{DateTime, TimeZone, Utc};

fn at(h: u32, m: u32, s: u32) -> DateTime<Utc> {
    // Built from local time so the formatted clock is the same in every timezone.
    chrono::Local
        .with_ymd_and_hms(2026, 10, 24, h, m, s)
        .unwrap()
        .with_timezone(&Utc)
}

const RUN: &str = "dddbee19-f151-4ee0-8473-93924f35e1d4";

fn call(id: &str, tool: ToolName, host: Option<&str>, cmd: Option<&str>) -> ToolCall {
    ToolCall {
        run_id: RUN.into(),
        call_id: id.into(),
        tool,
        host: host.map(Into::into),
        command: cmd.map(Into::into),
        path: None,
        args: serde_json::Value::Null,
    }
}

fn allow(c: ToolCall) -> AiEvent {
    AiEvent::Call {
        call: c,
        decision: Decision::Allow {
            reason: "read-only".into(),
        },
    }
}

fn deny(c: ToolCall, why: &str) -> AiEvent {
    AiEvent::Call {
        call: c,
        decision: Decision::Deny { reason: why.into() },
    }
}

fn ctx() -> FeedContext {
    FeedContext::with_width(78)
}

fn line(ev: &AiEvent, ctx: &mut FeedContext, now: DateTime<Utc>) -> Option<String> {
    event_line(&Style::plain(), ev, ctx, now)
}

/// An allowed read and its result, as the feed sees them: the line comes with the result.
fn settle(ev: &AiEvent, c: &mut FeedContext, t: DateTime<Utc>) -> Option<String> {
    let first = line(ev, c, t);
    let AiEvent::Call { call, .. } = ev else {
        return first;
    };
    if first.is_some() {
        return first;
    }
    let res = AiEvent::Result {
        run_id: call.run_id.clone(),
        call_id: call.call_id.clone(),
        exit_code: Some(0),
        output_sha256: String::new(),
        redactions: Vec::new(),
        duration_ms: Some(180),
        jailed: Some(true),
    };
    line(&res, c, t)
}

#[test]
fn allowed_read_waits_for_its_result_and_shows_its_timing() {
    let mut c = ctx();
    let ev = allow(call(
        "c1",
        ToolName::RunReadonly,
        Some("web-1"),
        Some("df -h /var/www"),
    ));
    assert_eq!(line(&ev, &mut c, at(17, 23, 42)), None);
    let res = AiEvent::Result {
        duration_ms: Some(180),
        jailed: Some(true),
        run_id: RUN.into(),
        call_id: "c1".into(),
        exit_code: Some(0),
        output_sha256: String::new(),
        redactions: vec![],
    };
    let l = line(&res, &mut c, at(17, 23, 43)).unwrap();
    assert!(
        l.starts_with("17:23:42  ✓ read          web-1   df -h /var/www")
            && l.ends_with("0.2 s · jail"),
        "{l}"
    );
    assert!(c.last_was_read());
}

#[test]
fn failed_result_names_its_call() {
    let mut c = ctx();
    line(
        &allow(call(
            "c1",
            ToolName::RunReadonly,
            Some("web-1"),
            Some("ls /nope"),
        )),
        &mut c,
        at(17, 0, 0),
    );
    let res = AiEvent::Result {
        duration_ms: None,
        jailed: None,
        run_id: RUN.into(),
        call_id: "c1".into(),
        exit_code: Some(2),
        output_sha256: String::new(),
        redactions: vec![Redaction {
            kind: "x".into(),
            count: 1,
        }],
    };
    let l = line(&res, &mut c, at(17, 0, 1)).unwrap();
    assert!(
        l.contains("✗ read") && l.contains("web-1") && l.ends_with("exit 2 · 1 redacted"),
        "{l}"
    );
    assert_eq!(l.chars().count(), 78);
}

#[test]
fn denial_says_why_on_the_right() {
    let mut c = FeedContext::with_width(100);
    let ev = deny(
        call(
            "c2",
            ToolName::RunReadonly,
            Some("web-1"),
            Some("touch /var/tmp/x"),
        ),
        "writes in a read-only call.",
    );
    let l = line(&ev, &mut c, at(17, 23, 58)).unwrap();
    assert_eq!(
        l,
        "17:23:58  ✗ read          web-1   touch /var/tmp/x                denied  writes in a read-only call"
    );
}

#[test]
fn list_hosts_has_no_host_column() {
    let mut c = ctx();
    let l = line(
        &allow(call("c0", ToolName::ListHosts, None, None)),
        &mut c,
        at(17, 23, 33),
    )
    .unwrap();
    assert_eq!(l, "17:23:33  ✓ list hosts    ");
}

fn plan_request() -> ApprovalRequest {
    let step = |id: &str, cmd: &str| Step {
        id: id.into(),
        host: Some("web-1".into()),
        action: StepAction::Run {
            command: cmd.into(),
        },
    };
    let analysis = Analysis {
        commands: vec![SimpleCommand {
            program: "mv".into(),
            args: vec!["/var/www/a".into(), "/var/tmp/x/".into()],
            wrappers: vec![],
            writes_to: vec![],
            reads_from: vec![],
            glob_args: vec![],
            cwd: None,
            tags: [RiskTag::Write].into_iter().collect(),
            rule: None,
        }],
        tags: [RiskTag::Write].into_iter().collect(),
        unknown_reason: None,
    };
    let plan = ChangePlan {
        change_id: "change-696de2f2".into(),
        run_id: RUN.into(),
        title: "Free 228 MB on web-1 /var/www".into(),
        reason: "full".into(),
        steps: vec![step("step-1", "mv /var/www/a /var/tmp/x/")],
        verify: vec![step("v1", "df"), step("v2", "test -f /var/tmp/x/a")],
        rollback: vec![step("r1", "mv /var/tmp/x/a /var/www/")],
    };
    ApprovalRequest {
        request_id: "440947ca-1111".into(),
        run_id: RUN.into(),
        client: "opencode 2.1.2".into(),
        tier: Tier::OutOfBand,
        subject: ApprovalSubject::Plan {
            plan,
            plan_hash: "486c2f5a99".into(),
            analyses: vec![Some(analysis)],
        },
        created_at: at(17, 24, 31).to_rfc3339(),
        expires_at: at(17, 29, 12).to_rfc3339(),
        reason: String::new(),
    }
}

#[test]
fn a_plan_card_counts_file_edits() {
    let mut req = plan_request();
    if let ApprovalSubject::Plan { plan, analyses, .. } = &mut req.subject {
        plan.steps.insert(
            0,
            Step {
                id: "step-0".into(),
                host: Some("web-1".into()),
                action: StepAction::EditFile {
                    path: "/etc/app/app.env".into(),
                    patch: "-PORT=8081\n+PORT=8080\n".into(),
                },
            },
        );
        analyses.insert(0, None);
    }
    let mut c = ctx();
    let text = request_lines(&Style::plain(), &req, &mut c, at(17, 24, 40), true).join("\n");
    assert!(text.contains("edits 1 path"), "{text}");
    assert!(text.contains("moves 1 path"), "{text}");
}

#[test]
fn plan_request_card_then_approval_and_change() {
    let mut c = ctx();
    let style = Style::plain();
    let card = request_lines(&style, &plan_request(), &mut c, at(17, 24, 31), true);
    assert_eq!(card.len(), 4, "{card:?}");
    assert!(
        card[0].starts_with("17:24:31  ◆ change plan   web-1   Free 228 MB"),
        "{}",
        card[0]
    );
    assert!(card[0].ends_with("waiting for you"));
    assert!(
        card[1].contains("moves 1 path") && card[1].contains("sudo no"),
        "{}",
        card[1]
    );
    assert!(card[2].starts_with("          1 step · 2 checks · 1 undo"));
    assert!(card[2].ends_with("expires in 4:41"), "{}", card[2]);
    assert!(card[3].contains("a approve    d deny    ⏎ open the full card"));
    let quiet = request_lines(&style, &plan_request(), &mut c, at(17, 24, 31), false);
    assert_eq!(quiet.len(), 3);

    let appr = AiEvent::Approval {
        request_id: "440947ca-1111".into(),
        run_id: RUN.into(),
        outcome: ApprovalOutcome::Approved {
            by: "ana".into(),
            channel: "cli".into(),
            grant: None,
        },
    };
    assert_eq!(
        line(&appr, &mut c, at(17, 24, 44)).unwrap(),
        "17:24:44  ✓ approved by ana                                      plan 486c2f5a"
    );
    c.width = 100;
    let chg = AiEvent::Change {
        run_id: RUN.into(),
        change_id: "change-696de2f2".into(),
        plan_hash: "486c2f5a99".into(),
        applied: true,
        undo_point: Some("u".into()),
    };
    assert_eq!(
        line(&chg, &mut c, at(17, 24, 47)).unwrap(),
        "17:24:47  ✓ applied       web-1   change 696de2f2                    undo with bssh ai undo 696de2f2"
    );
}

mod cases;
