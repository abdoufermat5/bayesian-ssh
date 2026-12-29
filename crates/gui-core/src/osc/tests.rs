use super::*;

#[test]
fn parses_osc7_cwd_with_percent_decoding() {
    let mut tracker = OscTracker::new();
    let events = tracker.feed_bytes(b"\x1b]7;file://prod-db-01/var/log/my%20app\x07");
    assert_eq!(
        events,
        vec![OscEvent::CwdChanged("/var/log/my app".to_string())]
    );
    assert_eq!(tracker.cwd(), Some("/var/log/my app"));
}

#[test]
fn parses_osc9_progress_states() {
    let mut tracker = OscTracker::new();
    let ev1 = tracker.feed_bytes(b"\x1b]9;4;1;42\x1b\\");
    assert_eq!(
        ev1,
        vec![OscEvent::ProgressChanged(OscProgress {
            state: ProgressState::Normal,
            percent: Some(42),
        })]
    );
    let ev2 = tracker.feed_bytes(b"\x1b]9;4;2;100\x07");
    assert_eq!(
        ev2,
        vec![OscEvent::ProgressChanged(OscProgress {
            state: ProgressState::Error,
            percent: Some(100),
        })]
    );
    let ev3 = tracker.feed_bytes(b"\x1b]9;4;0\x07");
    assert_eq!(
        ev3,
        vec![OscEvent::ProgressChanged(OscProgress {
            state: ProgressState::Hidden,
            percent: None,
        })]
    );
}

#[test]
fn tracks_osc133_lifecycle_and_error_block() {
    let mut tracker = OscTracker::new();
    tracker.feed_bytes(b"\x1b]7;file://bastion/etc/nginx\x07");
    let events = tracker.feed_bytes(
        b"\x1b]133;A\x07\x1b]133;B\x07nginx -t\x1b]133;C\x07nginx: [emerg] unexpected end of file\n\x1b]133;D;1\x07",
    );
    assert_eq!(events.len(), 2);
    assert!(matches!(&events[0], OscEvent::CommandStarted(cmd) if cmd == "nginx -t"));
    let err = tracker.last_error_block().expect("expected error block");
    assert_eq!(err.command, "nginx -t");
    assert_eq!(err.exit_code, Some(1));
    assert_eq!(err.cwd.as_deref(), Some("/etc/nginx"));
    assert!(err.output_tail.contains("unexpected end of file"));
}

#[test]
fn detects_kitty_and_sixel_protocols() {
    let mut tracker = OscTracker::new();
    let events = tracker.feed_bytes(b"\x1b_Ga=T,f=100;AAAA\x1b\\\x1bP0;1q\"1;1\x1b\\");
    assert_eq!(
        events,
        vec![
            OscEvent::ImageProtocolDetected("kitty".to_string()),
            OscEvent::ImageProtocolDetected("sixel".to_string()),
        ]
    );
}

#[test]
fn tracks_osc133_shell_run_state_transitions() {
    let mut tracker = OscTracker::new();
    assert_eq!(tracker.shell_state(), ShellRunState::Idle);
    assert_eq!(tracker.active_command(), None);

    tracker.feed_bytes(b"\x1b]133;A\x07");
    assert_eq!(tracker.shell_state(), ShellRunState::Prompt);

    tracker.feed_bytes(b"\x1b]133;B\x07");
    assert_eq!(tracker.shell_state(), ShellRunState::WaitingInput);

    tracker.feed_bytes(b"ls -la\x1b]133;C\x07");
    assert_eq!(tracker.shell_state(), ShellRunState::Running);
    assert_eq!(tracker.active_command(), Some("ls -la"));

    tracker.feed_bytes(b"\x1b]133;D;0\x07");
    assert_eq!(tracker.shell_state(), ShellRunState::Idle);
    assert_eq!(tracker.active_command(), None);

    // Interactive command marks shell as waiting for input during C.
    tracker.feed_bytes(b"\x1b]133;A\x07\x1b]133;B\x07\x1b]133;C;vim /etc/hosts\x07");
    assert_eq!(tracker.shell_state(), ShellRunState::WaitingInput);
    assert_eq!(tracker.active_command(), Some("vim /etc/hosts"));

    // Lingering capture is closed by A.
    tracker.feed_bytes(b"\x1b]133;D;0\x07\x1b]133;B\x07partial\x1b]133;A\x07");
    assert_eq!(tracker.shell_state(), ShellRunState::Prompt);
    tracker.feed_bytes(b"\x1b]133;C\x07");
    assert_eq!(tracker.active_command(), None);
}

#[test]
fn parses_osc633_shell_integration_alias() {
    let mut tracker = OscTracker::new();
    let cwd_events = tracker.feed_bytes(b"\x1b]633;P;Cwd=/srv/my\\x20app\x07");
    assert_eq!(
        cwd_events,
        vec![OscEvent::CwdChanged("/srv/my app".to_string())]
    );
    assert_eq!(tracker.cwd(), Some("/srv/my app"));

    tracker.feed_bytes(b"\x1b]633;A\x07");
    assert_eq!(tracker.shell_state(), ShellRunState::Prompt);
    tracker.feed_bytes(b"\x1b]633;B\x07");
    assert_eq!(tracker.shell_state(), ShellRunState::WaitingInput);
    tracker.feed_bytes(b"\x1b]633;E;echo\\x20a\\x3bb;nonce123\x07");
    let start_ev = tracker.feed_bytes(b"\x1b]633;C\x07");
    assert_eq!(
        start_ev,
        vec![OscEvent::CommandStarted("echo a;b".to_string())]
    );
    assert_eq!(tracker.shell_state(), ShellRunState::Running);
    assert_eq!(tracker.active_command(), Some("echo a;b"));

    let finish_ev = tracker.feed_bytes(b"ok\n\x1b]633;D;0\x07");
    assert_eq!(tracker.shell_state(), ShellRunState::Idle);
    assert_eq!(finish_ev.len(), 1);
    assert!(matches!(
        &finish_ev[0],
        OscEvent::CommandFinished(block)
            if block.command == "echo a;b"
                && block.cwd.as_deref() == Some("/srv/my app")
                && block.exit_code == Some(0)
    ));
}

#[test]
fn detects_interactive_commands_without_common_false_positives() {
    for cmd in [
        "sudo systemctl restart nginx",
        "su - root",
        "vim /etc/hosts",
        "/usr/bin/vi a.txt",
        "nvim",
        "nano config.toml",
        "emacs",
        "less /var/log/syslog",
        "more file",
        "man ssh",
        "top",
        "htop",
        "btop",
        "passwd",
        "ssh prod-01",
        "scp a b:c",
        "sftp host",
        "tmux attach",
        "screen -r",
        "watch -n 1 ls",
        "tail -f /var/log/syslog",
        "tail -fn 100 /var/log/syslog",
        "journalctl -f",
        "journalctl -fu nginx",
        "docker exec -it app bash",
        "docker exec -i -t app sh",
        "kubectl exec -it pod-0 -- bash",
        "git rebase -i HEAD~3",
        "git commit",
        "git commit -a",
        "git commit --amend",
        "ls | less",
        "cd /etc && sudo -n vim hosts",
    ] {
        assert!(
            is_likely_interactive_command(cmd),
            "expected interactive: {cmd}"
        );
    }

    for cmd in [
        "",
        "ls -la",
        "echo \"sudo vim\"",
        "sudo -n true",
        "sudo -n systemctl status nginx",
        "tail -n 20 /var/log/syslog",
        "journalctl -u nginx -n 50",
        "docker exec app ls",
        "docker exec -i app sh",
        "kubectl exec pod-0 -- ls",
        "git rebase main",
        "git commit -m \"fix: handle ; edge case\"",
        "git commit -am \"quick fix\"",
        "git commit --amend --no-edit",
    ] {
        assert!(
            !is_likely_interactive_command(cmd),
            "expected non-interactive: {cmd}"
        );
    }
}
