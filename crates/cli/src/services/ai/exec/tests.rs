use super::*;
use crate::services::ai::types::JailKind;

fn conn() -> Connection {
    Connection {
        key_path: Some("/home/alice/.ssh/id_ed25519".into()),
        ..Connection::new("web-1".into(), "web-1.example".into(), "alice".into(), 22)
    }
}

fn limits() -> ExecLimits {
    ExecLimits {
        timeout: Duration::from_secs(5),
        max_output_bytes: 1024,
    }
}

#[test]
fn plain_mode_keeps_command_and_sets_limits() {
    let exec = AiExecutor::new(&AppConfig::default());
    let (c, cmd, opts) = exec
        .prepare(&conn(), "uptime", &ExecMode::Plain, &limits())
        .unwrap();
    assert_eq!(c.user, "alice");
    assert_eq!(cmd, "uptime");
    assert_eq!(opts.timeout, Some(Duration::from_secs(5)));
    assert_eq!(opts.max_output_bytes, Some(1024));
    assert!(opts.non_interactive, "AI exec must never prompt");
    assert!(opts.cert_auth.is_none());
    // The connect phase is bounded, and never longer than the command's own limit.
    assert_eq!(opts.connect_timeout, Some(Duration::from_secs(5)));
}

#[test]
fn connect_timeout_is_capped() {
    let exec = AiExecutor::new(&AppConfig::default());
    let l = ExecLimits {
        timeout: Duration::from_secs(600),
        ..limits()
    };
    let (_, _, opts) = exec.prepare(&conn(), "x", &ExecMode::Plain, &l).unwrap();
    assert_eq!(opts.connect_timeout, Some(CONNECT_TIMEOUT));
}

#[cfg(unix)]
#[test]
fn every_call_of_a_run_shares_one_control_directory() {
    let config = AppConfig::default();
    let exec = AiExecutor::new(&config);
    let (_, _, first) = exec
        .prepare(&conn(), "a", &ExecMode::Plain, &limits())
        .unwrap();
    let (_, _, second) = exec
        .prepare(&conn(), "b", &ExecMode::Plain, &limits())
        .unwrap();
    let dir = first.control_dir.expect("control dir");
    assert_eq!(
        Some(dir.clone()),
        second.control_dir,
        "one directory per run"
    );
    // Either the environment's ai dir, or the short temp fallback a deep config
    // path forces (a `%C` socket address is 40 bytes of a 108-byte limit).
    let under_ai = crate::services::ai::ai_dir(&config).join("ssh");
    assert!(
        dir.starts_with(&under_ai) || dir.starts_with(std::env::temp_dir()),
        "{dir:?}"
    );
    // `ControlPath` is this directory plus `/` and the 40-character hash.
    assert!(dir.as_os_str().len() + 41 <= 100, "{dir:?} is too long");
}

#[test]
fn certified_through_a_bastion_keeps_the_users_hop_login() {
    let tmp = tempfile::tempdir().unwrap();
    let config = AppConfig {
        database_path: tmp.path().join("bssh.db"),
        ..AppConfig::default()
    };
    cert::init_ca(&config, None).expect("ca");
    let exec = AiExecutor::new(&config);
    let mut bastioned = conn();
    bastioned.bastion = Some("bastion.example".into());
    let (agent, cmd, opts) = exec
        .prepare(&bastioned, "id", &ExecMode::Certified, &limits())
        .unwrap();
    assert_eq!(cmd, "id");
    assert_eq!(agent.user, cert::AGENT_PRINCIPAL);
    assert_eq!(
        agent.bastion_user.as_deref(),
        Some("alice"),
        "the hop must log in as the user, not as bssh-agent"
    );
    assert_eq!(
        agent.key_path.as_deref(),
        Some("/home/alice/.ssh/id_ed25519"),
        "the original key is needed for the hop (the target uses the certificate)"
    );
    assert!(opts.control_dir.is_none(), "a certificate is per-command");
}

#[test]
fn jailed_mode_goes_through_jail_wrap() {
    // A jail that can't be built must fail the call, never fall back to plain.
    let exec = AiExecutor::new(&AppConfig::default()).with_read_paths(vec!["/var/log".into()]);
    let res = exec.prepare(&conn(), "ls", &ExecMode::Jailed(JailKind::None), &limits());
    assert!(res.is_err(), "JailKind::None cannot run jailed");
}

#[test]
fn jailed_mode_passes_the_policys_deny_paths_to_the_wrapper() {
    let exec = AiExecutor::new(&AppConfig::default())
        .with_read_paths(vec!["/var/log/**".into()])
        .with_deny_paths(vec!["/etc/shadow".into(), "/root/.ssh".into()]);
    let (c, cmd, _) = exec
        .prepare(
            &conn(),
            "cat /var/log/app.log",
            &ExecMode::Jailed(JailKind::Bubblewrap),
            &limits(),
        )
        .unwrap();
    assert_eq!(c.user, "alice", "the plain jail runs as the login user");
    // The wrapping shell layer re-quotes the script, so match the paths, not the quoting.
    assert!(cmd.contains("for m in"), "{cmd}");
    assert!(
        cmd.contains("/etc/shadow") && cmd.contains("/root/.ssh"),
        "{cmd}"
    );
    assert!(cmd.contains("--tmpfs \"$m\""), "{cmd}");
}

#[test]
fn jailed_as_agent_runs_the_wrapped_command_under_a_certificate() {
    use russh::keys::ssh_key::Certificate;

    let tmp = tempfile::tempdir().unwrap();
    let config = AppConfig {
        database_path: tmp.path().join("bssh.db"),
        ..AppConfig::default()
    };
    cert::init_ca(&config, None).expect("ca");
    let exec = AiExecutor::new(&config)
        .with_read_paths(vec!["/var/log/**".into()])
        .with_deny_paths(vec!["/root/.ssh".into()]);
    let (c, cmd, opts) = exec
        .prepare(
            &conn(),
            "cat /var/log/app.log",
            &ExecMode::JailedAsAgent(JailKind::Bubblewrap),
            &limits(),
        )
        .unwrap();
    assert_eq!(c.user, cert::AGENT_PRINCIPAL);
    assert!(
        c.key_path.is_none(),
        "only the certificate may authenticate"
    );
    assert!(cmd.starts_with("sh -c "), "{cmd}");
    assert!(cmd.contains("for m in"), "{cmd}");
    assert!(cmd.contains("/root/.ssh"), "{cmd}");
    // The certificate runs the jail, not the bare command.
    let cert = Certificate::from_openssh(&opts.cert_auth.expect("certificate").certificate_openssh)
        .expect("parse certificate");
    assert_eq!(
        cert.critical_options()
            .get("force-command")
            .map(String::as_str),
        Some(cmd.as_str())
    );
    assert_eq!(cert.valid_principals(), [cert::AGENT_PRINCIPAL]);
}

#[test]
fn jailed_as_agent_errors_clearly_without_a_ca() {
    let exec = AiExecutor::new(&AppConfig::default());
    let err = exec
        .prepare(
            &conn(),
            "cat /var/log/app.log",
            &ExecMode::JailedAsAgent(JailKind::Landlock),
            &limits(),
        )
        .unwrap_err()
        .to_string();
    assert!(err.contains("not supported yet"), "{err}");
}

#[test]
fn certified_mode_errors_clearly_without_a_ca() {
    let exec = AiExecutor::new(&AppConfig::default());
    let err = exec
        .prepare(
            &conn(),
            "systemctl reload nginx",
            &ExecMode::Certified,
            &limits(),
        )
        .unwrap_err()
        .to_string();
    assert!(err.contains("not supported yet"), "{err}");
}

#[test]
fn result_mapping_plain_exit() {
    let r = to_exec_result(
        LimitedOutput {
            stdout: b"ok\n".to_vec(),
            stderr: b"warn\n".to_vec(),
            exit_code: Some(3),
            truncated: false,
            timed_out: false,
        },
        Duration::from_millis(42),
    );
    assert_eq!(r.stdout, "ok\n");
    assert_eq!(r.stderr, "warn\n");
    assert_eq!(r.exit_code, Some(3));
    assert!(!r.truncated && !r.timed_out);
    assert_eq!(r.duration_ms, 42);
}

#[test]
fn result_mapping_timeout_has_no_exit_code() {
    let r = to_exec_result(
        LimitedOutput {
            stdout: b"partial".to_vec(),
            exit_code: None,
            timed_out: true,
            ..LimitedOutput::default()
        },
        Duration::from_secs(5),
    );
    assert_eq!(r.exit_code, None);
    assert!(r.timed_out);
    assert_eq!(r.stdout, "partial");
}

#[test]
fn result_mapping_missing_status_is_minus_one() {
    let r = to_exec_result(LimitedOutput::default(), Duration::ZERO);
    assert_eq!(r.exit_code, Some(-1));
}

#[test]
fn invalid_utf8_is_replaced() {
    let r = to_exec_result(
        LimitedOutput {
            stdout: vec![b'a', 0xff, b'b'],
            exit_code: Some(0),
            ..LimitedOutput::default()
        },
        Duration::ZERO,
    );
    assert_eq!(r.stdout, "a\u{fffd}b");
}

#[test]
fn locked_vault_maps_to_the_frozen_ai_string() {
    let mapped = map_vault_error(anyhow::anyhow!(
        "the stored credential vault is locked; set BSSH_CREDENTIAL_PASSPHRASE or run interactively"
    ));
    assert_eq!(mapped.to_string(), VAULT_LOCKED_ERROR);
}

#[test]
fn missing_password_maps_after_interactive_auth_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let config = AppConfig {
        database_path: tmp.path().join("bssh.db"),
        ..AppConfig::default()
    };
    let conn = Connection::new("web-1".into(), "web-1.example".into(), "alice".into(), 22);
    let mapped = map_ai_auth_error(
        &config,
        &conn,
        anyhow::anyhow!("needs interactive auth; use a key or ssh-agent"),
    );
    assert_eq!(mapped.to_string(), MISSING_STORED_PASSWORD_ERROR);
}

#[test]
fn truncation_does_not_leave_half_a_character() {
    // "é" is 0xC3 0xA9; the cap cut after the first byte.
    let r = to_exec_result(
        LimitedOutput {
            stdout: vec![b'a', 0xC3],
            exit_code: Some(0),
            truncated: true,
            ..LimitedOutput::default()
        },
        Duration::ZERO,
    );
    assert_eq!(r.stdout, "a");
    assert!(r.truncated);
}
