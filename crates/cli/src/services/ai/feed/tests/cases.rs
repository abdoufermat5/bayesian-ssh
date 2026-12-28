use super::*;

#[test]
fn denied_approval_and_expiry() {
    let mut c = ctx();
    let d = AiEvent::Approval {
        request_id: "abcdef012345".into(),
        run_id: RUN.into(),
        outcome: ApprovalOutcome::Denied {
            by: "ana".into(),
            reason: Some("too broad".into()),
        },
    };
    let l = line(&d, &mut c, at(1, 2, 3)).unwrap();
    assert!(
        l.contains("✗ denied by ana: too broad") && l.ends_with("request abcdef01"),
        "{l}"
    );
    let e = AiEvent::Approval {
        request_id: "abcdef012345".into(),
        run_id: RUN.into(),
        outcome: ApprovalOutcome::Expired,
    };
    assert!(
        line(&e, &mut c, at(1, 2, 4))
            .unwrap()
            .contains("request expired")
    );
}

#[test]
fn run_ended_counts_calls_denials_and_changes() {
    let mut c = FeedContext::with_width(110);
    c.note_run(RUN, "opencode");
    line(
        &allow(call("a", ToolName::RunReadonly, Some("h"), Some("ls"))),
        &mut c,
        at(1, 0, 0),
    );
    line(
        &deny(call("b", ToolName::Run, Some("h"), Some("rm x")), "no"),
        &mut c,
        at(1, 0, 1),
    );
    line(
        &AiEvent::Change {
            run_id: RUN.into(),
            change_id: "c".into(),
            plan_hash: "h".into(),
            applied: true,
            undo_point: None,
        },
        &mut c,
        at(1, 0, 2),
    );
    let l = line(
        &AiEvent::RunEnded {
            run_id: RUN.into(),
            reason: "client disconnected".into(),
        },
        &mut c,
        at(17, 25, 10),
    )
    .unwrap();
    assert_eq!(
        l,
        "17:25:10  ○ opencode disconnected · 2 calls · 1 denied · 1 change        report: bssh ai log dddbee19 --report"
    );
}

#[test]
fn header_line_has_the_run_facts_and_since_on_the_right() {
    let h = RunHeader {
        client: "opencode 2.1.2".into(),
        run_id: "dddbee19-f151".into(),
        policy: "default".into(),
        on_behalf_of: "ana".into(),
        hosts: vec!["web-1".into()],
        started_at: at(17, 23, 20).to_rfc3339(),
    };
    let l = run_header(&Style::plain(), &h, 100);
    assert!(l.starts_with(
        "● opencode 2.1.2   run dddbee19   policy default   on behalf of ana   hosts web-1"
    ));
    assert!(l.ends_with("since 17:23:20"));
    assert_eq!(l.chars().count(), 100);
}

#[test]
fn long_commands_truncate_to_the_width_and_escape_codes_are_dropped() {
    let mut c = FeedContext::with_width(60);
    let cmd = format!("echo \x1b[31m{}", "x".repeat(200));
    let l = line(
        &allow(call("c", ToolName::Run, Some("web-1"), Some(&cmd))),
        &mut c,
        at(1, 2, 3),
    )
    .unwrap();
    assert_eq!(ui::display_width(&l), 60, "{l}");
    assert!(l.ends_with('…') && !l.contains('\x1b'), "{l}");
}

#[test]
fn a_long_meta_is_cut_to_the_line() {
    let mut c = FeedContext::with_width(80);
    let ev = deny(
        call(
            "c",
            ToolName::RunReadonly,
            Some("web-1"),
            Some("touch /var/tmp/x"),
        ),
        &"this host has no read-only jail and the command is not read-only ".repeat(3),
    );
    let l = line(&ev, &mut c, at(1, 0, 0)).unwrap();
    assert!(ui::display_width(&l) <= 80 && l.ends_with('…'), "{l}");
}

#[test]
fn meta_wins_over_text_when_both_do_not_fit() {
    let mut c = FeedContext::with_width(80);
    let ev = deny(
        call("c", ToolName::Run, Some("web-1"), Some(&"y".repeat(100))),
        "writes in a read-only call",
    );
    let l = line(&ev, &mut c, at(1, 2, 3)).unwrap();
    assert!(
        l.ends_with("denied  writes in a read-only call") && ui::display_width(&l) <= 80,
        "{l}"
    );
}

#[test]
fn folder_hides_the_fourth_read_on_and_notes_how_many() {
    let style = Style::plain();
    let mut c = ctx();
    let mut f = Folder::default();
    let mut shown = Vec::new();
    for i in 0..25 {
        let ev = allow(call(
            &format!("c{i}"),
            ToolName::RunReadonly,
            Some("web-1"),
            Some("ls"),
        ));
        let l = settle(&ev, &mut c, at(1, 0, i));
        shown.extend(f.push(&style, c.last_was_read(), l));
    }
    assert_eq!(shown.len(), 3);
    let d = deny(
        call("d", ToolName::RunReadonly, Some("web-1"), Some("touch x")),
        "writes",
    );
    let l = line(&d, &mut c, at(1, 1, 0));
    let out = f.push(&style, c.last_was_read(), l);
    assert_eq!(out.len(), 2);
    assert_eq!(out[0], "          … 22 more reads, all allowed");
    assert!(out[1].contains("✗ read"));
    // A new streak starts over.
    let ev = allow(call("e", ToolName::RunReadonly, Some("web-1"), Some("ls")));
    let l = settle(&ev, &mut c, at(1, 2, 0));
    assert_eq!(f.push(&style, c.last_was_read(), l).len(), 1);
}

#[test]
fn three_reads_do_not_fold_and_toggling_shows_everything() {
    let style = Style::plain();
    let mut c = ctx();
    let mut f = Folder::default();
    let mut n = 0;
    for i in 0..3 {
        let ev = allow(call(&format!("c{i}"), ToolName::ReadFile, Some("h"), None));
        let l = settle(&ev, &mut c, at(1, 0, i));
        n += f.push(&style, c.last_was_read(), l).len();
    }
    assert_eq!(n, 3);
    assert!(!f.toggle());
    let mut n = 0;
    for i in 0..10 {
        let ev = allow(call(&format!("d{i}"), ToolName::ReadFile, Some("h"), None));
        let l = settle(&ev, &mut c, at(1, 0, i));
        n += f.push(&style, c.last_was_read(), l).len();
    }
    assert_eq!(n, 10);
}

#[test]
fn flush_prints_the_note_once() {
    let style = Style::plain();
    let mut c = ctx();
    let mut f = Folder::default();
    for i in 0..5 {
        let ev = allow(call(&format!("c{i}"), ToolName::Observe, Some("h"), None));
        let l = settle(&ev, &mut c, at(1, 0, i));
        f.push(&style, c.last_was_read(), l);
    }
    assert_eq!(
        f.flush(&style).unwrap(),
        "          … 2 more reads, all allowed"
    );
    assert_eq!(f.flush(&style), None);
}

#[test]
fn color_marks_the_verdict_and_keeps_the_layout() {
    let color = Style {
        color: true,
        unicode: true,
    };
    let mut c = ctx();
    let ev = deny(call("c", ToolName::Run, Some("h"), Some("rm x")), "no");
    let l = event_line(&color, &ev, &mut c, at(1, 2, 3)).unwrap();
    assert!(
        l.contains("\x1b[31m✗\x1b[0m") && l.contains("\x1b[31mdenied  no\x1b[0m"),
        "{l:?}"
    );
    assert_eq!(ui::display_width(&l), 78);
}

#[test]
fn ascii_fallback_has_no_unicode_marks() {
    let ascii = Style {
        color: false,
        unicode: false,
    };
    let mut c = ctx();
    let l = event_line(
        &ascii,
        &allow(call("c", ToolName::Run, Some("h"), Some("ls"))),
        &mut c,
        at(1, 2, 3),
    )
    .unwrap();
    assert!(l.contains("+ run"), "{l}");
}
