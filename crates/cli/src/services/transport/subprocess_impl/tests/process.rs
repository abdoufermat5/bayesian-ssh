use super::argv::batch_extras;
use super::c;
use crate::config::HostKeyPolicy;
use crate::services::transport::subprocess_impl::SubprocessTransport;
use crate::services::transport::subprocess_impl::argv::{ArgvExtras, ShellExtras};
use crate::services::transport::subprocess_impl::interactive::{
    AuthPrompt, auth_prompt_kind, cert_through_kerberos_bastion, extract_between_markers,
    interactive_payload, needs_tty, prompt_error,
};
use crate::services::transport::subprocess_impl::process::{
    classify_ssh_failure, run_argv_limited, write_cert_files,
};
use crate::services::transport::types::{CertAuth, ExecOptions, LimitedOutput};
use std::path::PathBuf;

fn out(exit: Option<i32>, stderr: &str) -> LimitedOutput {
    LimitedOutput {
        stderr: stderr.as_bytes().to_vec(),
        exit_code: exit,
        ..LimitedOutput::default()
    }
}

#[test]
fn permission_denied_becomes_an_actionable_error() {
    let err = classify_ssh_failure(
        &out(
            Some(255),
            "alice@host: Permission denied (publickey,password).\n",
        ),
        None,
    )
    .expect("ssh failure")
    .to_string();
    assert!(
        err.contains("needs interactive auth; use a key or ssh-agent"),
        "{err}"
    );
    assert!(err.contains("Permission denied"), "{err}");
}

#[test]
fn a_refused_bastion_login_names_the_bastion() {
    let mut conn = c(false, Some("bastion.corp"), None);
    conn.bastion_user = Some("alice".into());
    let err = classify_ssh_failure(
        &out(
            Some(255),
            "alice@bastion.corp: Permission denied (publickey).\n",
        ),
        Some(&conn),
    )
    .expect("ssh failure")
    .to_string();
    assert!(
        err.contains("the bastion bastion.corp refused the login"),
        "{err}"
    );
    assert!(err.contains("alice@bastion.corp"), "{err}");
    assert!(!err.contains("needs interactive auth"), "{err}");

    // The target itself refusing a key keeps the key/agent advice.
    let err = classify_ssh_failure(
        &out(
            Some(255),
            "deploy@target.example: Permission denied (publickey).\n",
        ),
        Some(&conn),
    )
    .expect("ssh failure")
    .to_string();
    assert!(err.contains("needs interactive auth"), "{err}");
}

#[test]
fn a_bastion_that_forbids_forwarding_suggests_an_interactive_bastion() {
    let mut conn = c(false, Some("bastion.corp"), None);
    conn.name = "web-1".into();
    let err = classify_ssh_failure(
        &out(
            Some(255),
            "channel 0: open failed: administratively prohibited: open failed\n\
                 Connection closed by UNKNOWN port 65535\n",
        ),
        Some(&conn),
    )
    .expect("ssh failure")
    .to_string();
    assert!(err.contains("forbids TCP forwarding"), "{err}");
    assert!(err.contains("bssh edit web-1 --kerberos true"), "{err}");
}

#[test]
fn a_gssapi_rejection_points_at_the_ticket() {
    let mut conn = c(true, Some("bastion.corp"), None);
    conn.bastion_user = Some("alice".into());
    let err = classify_ssh_failure(
        &out(
            Some(255),
            "alice@bastion.corp: Permission denied (gssapi-with-mic,publickey).\n",
        ),
        Some(&conn),
    )
    .expect("ssh failure")
    .to_string();
    assert!(err.contains("Kerberos login failed"), "{err}");
    assert!(err.contains("klist") && err.contains("kinit"), "{err}");
}

#[test]
fn other_ssh_failures_keep_their_message() {
    let err = classify_ssh_failure(
        &out(
            Some(255),
            "ssh: connect to host h port 22: Connection refused\n",
        ),
        None,
    )
    .expect("ssh failure")
    .to_string();
    assert!(err.contains("Connection refused"), "{err}");
}

#[test]
fn remote_failures_are_results_not_errors() {
    // The remote command's own exit codes are data, even 255 without an ssh message.
    assert!(classify_ssh_failure(&out(Some(1), "Permission denied\n"), None).is_none());
    assert!(classify_ssh_failure(&out(Some(255), "boom\n"), None).is_none());
    assert!(classify_ssh_failure(&out(Some(0), ""), None).is_none());
}

#[test]
fn auth_prompts_are_detected_case_insensitively() {
    assert_eq!(
        auth_prompt_kind("alice@bastion's Password: "),
        Some(AuthPrompt::Password)
    );
    assert_eq!(
        auth_prompt_kind("PASSCODE (or press Ctrl-C):"),
        Some(AuthPrompt::OneTimeCode)
    );
    assert_eq!(
        auth_prompt_kind("Enter verification code: "),
        Some(AuthPrompt::OneTimeCode)
    );
    assert_eq!(
        auth_prompt_kind("YubiKey OTP: "),
        Some(AuthPrompt::OneTimeCode)
    );
    assert_eq!(
        auth_prompt_kind("One-time password: "),
        Some(AuthPrompt::OneTimeCode)
    );
    assert_eq!(
        auth_prompt_kind("MFA required"),
        Some(AuthPrompt::OneTimeCode)
    );
    assert_eq!(
        auth_prompt_kind("2FA token:"),
        Some(AuthPrompt::OneTimeCode)
    );
    assert_eq!(
        auth_prompt_kind("Enter PIN for Yubikey:"),
        Some(AuthPrompt::OneTimeCode)
    );
    // A banner or MOTD is not a prompt.
    assert_eq!(
        auth_prompt_kind("Welcome to bastion corp. Use of this system is logged.\n$ "),
        None
    );
}

#[test]
fn the_prompt_error_names_the_bastion_and_the_way_out() {
    let err = prompt_error(
        &c(true, Some("bastion.corp"), None),
        AuthPrompt::OneTimeCode,
    )
    .to_string();
    assert!(
        err.contains("the bastion bastion.corp asks for a one-time code"),
        "{err}"
    );
    assert!(err.contains("agents cannot answer prompts"), "{err}");
    assert!(err.contains("key, ssh-agent or a Kerberos ticket"), "{err}");
}

#[test]
fn a_certificate_through_a_kerberos_bastion_explains_why_it_cannot_pass() {
    let mut conn = c(true, Some("bastion.corp"), None);
    conn.name = "web-1".into();
    let err = cert_through_kerberos_bastion(&conn).to_string();
    assert!(err.contains("web-1 is behind a Kerberos bastion"), "{err}");
    assert!(
        err.contains("certificate (bssh-agent) logins cannot pass"),
        "{err}"
    );
    assert!(err.contains("run as your user"), "{err}");
}

#[test]
fn shell_argv_for_an_agent_on_an_interactive_bastion_carries_target_credentials() {
    // Without forward_agent: BatchMode, no -A, but TGT delegation so the
    // bastion can GSSAPI-auth to the target.
    let conn = c(true, Some("bastion.corp"), None);
    let extras = ShellExtras {
        non_interactive: true,
        connect_timeout_secs: Some(12),
    };
    let argv =
        SubprocessTransport::build_shell_argv_ext(&conn, HostKeyPolicy::AcceptNew, true, &extras);
    let has = |s: &str| argv.iter().any(|a| a == s);
    assert!(has("BatchMode=yes"), "{argv:?}");
    assert!(has("ConnectTimeout=12"), "{argv:?}");
    assert!(has("GSSAPIAuthentication=yes"), "{argv:?}");
    assert!(has("GSSAPIDelegateCredentials=yes"), "{argv:?}");
    assert!(!has("-K"), "flag form: {argv:?}");
    assert!(!has("-A"), "forward_agent is off: {argv:?}");
    assert!(has("ClearAllForwardings=yes"), "{argv:?}");
    let dd = argv.iter().position(|a| a == "--").expect("--");
    assert_eq!(argv[dd + 1], "alice@bastion.corp");
    assert_eq!(argv[dd + 2], "alice@target.example");

    // With forward_agent: -A is required when the target wants the user's key.
    let mut fwd = conn;
    fwd.forward_agent = true;
    let argv =
        SubprocessTransport::build_shell_argv_ext(&fwd, HostKeyPolicy::AcceptNew, true, &extras);
    assert!(argv.iter().any(|a| a == "-A"), "{argv:?}");
    assert!(
        !argv.iter().any(|a| a == "ClearAllForwardings=yes"),
        "{argv:?}"
    );
    assert!(argv.iter().any(|a| a == "GSSAPIDelegateCredentials=yes"));
}

#[test]
fn direct_kerberos_exec_argv_does_not_delegate() {
    let conn = c(true, None, None);
    let argv =
        SubprocessTransport::build_exec_argv_with(&conn, "id", "accept-new", &batch_extras());
    assert!(!argv.contains(&"-K".to_string()), "{argv:?}");
    assert!(argv.contains(&"GSSAPIAuthentication=yes".to_string()));
    assert!(argv.contains(&"GSSAPIDelegateCredentials=no".to_string()));
    // Interactive CLI exec keeps `-K` (a human may be watching).
    let cli = SubprocessTransport::build_exec_argv(&conn, "id", "accept-new");
    assert!(cli.contains(&"-K".to_string()), "{cli:?}");
}

#[test]
fn control_master_is_only_for_batch_calls_without_a_certificate() {
    let conn = c(false, Some("b.example"), None);
    let dir = PathBuf::from("/run/bssh/ssh");
    let extras = ArgvExtras {
        control_dir: Some(dir.clone()),
        ..batch_extras()
    };
    let argv = SubprocessTransport::build_exec_argv_with(&conn, "id", "accept-new", &extras);
    assert!(argv.contains(&"ControlMaster=auto".to_string()), "{argv:?}");
    assert!(argv.contains(&"ControlPath=/run/bssh/ssh/%C".to_string()));
    assert!(argv.contains(&"ControlPersist=60".to_string()));

    // Certificates are one identity per command: sharing would reuse the wrong one.
    let cert = ArgvExtras {
        cert: Some((PathBuf::from("/t/id"), PathBuf::from("/t/id-cert.pub"))),
        ..batch_extras()
    };
    let argv = SubprocessTransport::build_exec_argv_with(&conn, "id", "accept-new", &cert);
    assert!(
        !argv.iter().any(|a| a.starts_with("ControlMaster")),
        "{argv:?}"
    );

    // A plain CLI exec never shares connections behind the user's back.
    let cli = SubprocessTransport::build_exec_argv(&conn, "id", "accept-new");
    assert!(
        !cli.iter().any(|a| a.starts_with("ControlMaster")),
        "{cli:?}"
    );
}

#[test]
fn the_echoed_payload_never_contains_a_marker() {
    let p = interactive_payload("BSSH_00ff", "uptime");
    assert!(!p.contains("BSSH_00ff_START"), "{p}");
    assert!(!p.contains("BSSH_00ff_END"), "{p}");
    // One logical command, terminated once: the shell reads it all before running it.
    assert_eq!(p.matches('\n').count(), 2, "{p}");
    assert!(p.contains("{ uptime\n}"), "{p}");
}

#[test]
fn only_output_between_the_markers_is_kept() {
    // Shaped like qupload01v: zsh with a coloured prompt, PROMPT_SP, and the line
    // editor echoing the whole payload before it runs.
    let raw = "banner\r\n\x1b[1m%\x1b[0m   \r \r\r<16:29>[cs-x:~]\x1b[0m$ u\x08uptime; echo 'M''_END'\r\r\n\
                   M_START\r\n 16:29:20 up 26 days\r\nM_END\r\n\x1b[1m%\x1b[0m  <16:29>[cs-x:~]$ \r\n";
    let (lines, start, end) = extract_between_markers(raw, "M_START", "M_END");
    assert!(start && end);
    assert_eq!(lines, vec![" 16:29:20 up 26 days"]);

    // Output with no final newline shares its line with the END marker.
    let raw = "M_START\r\nline one\r\naGk=M_END\r\n";
    let (lines, _, _) = extract_between_markers(raw, "M_START", "M_END");
    assert_eq!(lines, vec!["line one", "aGk="]);

    // No START marker: nothing is output (the caller turns this into an error).
    let (lines, start, _) = extract_between_markers("banner\r\nbye\r\n", "M_START", "M_END");
    assert!(!start && lines.is_empty());
}

#[test]
fn needs_tty_detects_the_ssh_messages() {
    assert!(needs_tty(b"", b"sudo: you must have a pseudo-terminal"));
    assert!(needs_tty(b"sudo: option -t required", b""));
    assert!(!needs_tty(b"hello", b"world"));
}

#[cfg(unix)]
mod run {
    use super::*;
    use std::time::{Duration, Instant};

    fn sh(script: &str, opts: &ExecOptions) -> LimitedOutput {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        rt.block_on(run_argv_limited(
            "sh",
            &["-c".to_string(), script.to_string()],
            opts,
            None,
        ))
        .expect("run")
    }

    #[test]
    fn collects_output_and_exit_code() {
        let out = sh("echo out; echo err >&2; exit 3", &ExecOptions::default());
        assert_eq!(out.stdout, b"out\n");
        assert_eq!(out.stderr, b"err\n");
        assert_eq!(out.exit_code, Some(3));
        assert!(!out.truncated && !out.timed_out);
    }

    #[test]
    fn timeout_kills_the_child_and_keeps_partial_output() {
        let opts = ExecOptions {
            timeout: Some(Duration::from_millis(400)),
            ..ExecOptions::default()
        };
        let started = Instant::now();
        let out = sh("echo partial; exec sleep 30", &opts);
        assert!(started.elapsed() < Duration::from_secs(10), "did not wait");
        assert!(out.timed_out);
        assert_eq!(out.exit_code, None);
        assert_eq!(out.stdout, b"partial\n");
    }

    #[test]
    fn timeout_leaves_no_child_running() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pidfile = dir.path().join("pid");
        let script = format!("echo $$ > {}; exec sleep 30", pidfile.display());
        let opts = ExecOptions {
            timeout: Some(Duration::from_millis(500)),
            ..ExecOptions::default()
        };
        let out = sh(&script, &opts);
        assert!(out.timed_out);
        let pid = std::fs::read_to_string(&pidfile)
            .expect("pid file")
            .trim()
            .to_string();
        // The process is gone (or a zombie already reaped): /proc has no live entry.
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        assert!(
            stat.is_empty() || stat.contains(") Z "),
            "still running: {stat}"
        );
    }

    #[test]
    fn caps_each_stream_and_marks_truncated() {
        let opts = ExecOptions {
            max_output_bytes: Some(100),
            ..ExecOptions::default()
        };
        // 200 KB on stdout, 50 bytes on stderr: only stdout exceeds the cap.
        let out = sh(
            "head -c 200000 /dev/zero | tr '\\0' x; echo 'short error' >&2; exit 0",
            &opts,
        );
        assert_eq!(out.stdout.len(), 100);
        assert!(out.stdout.iter().all(|b| *b == b'x'));
        assert_eq!(out.stderr, b"short error\n");
        assert!(out.truncated);
        assert_eq!(
            out.exit_code,
            Some(0),
            "the command was drained, not killed"
        );
    }

    #[test]
    fn output_under_the_cap_is_not_truncated() {
        let opts = ExecOptions {
            max_output_bytes: Some(100),
            ..ExecOptions::default()
        };
        let out = sh("printf 'x%.0s' $(seq 1 100)", &opts);
        assert_eq!(out.stdout.len(), 100);
        assert!(!out.truncated, "exactly the cap fits");
    }

    #[test]
    fn missing_program_is_an_error() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let res = rt.block_on(run_argv_limited(
            "/nonexistent/ssh-binary",
            &[],
            &ExecOptions::default(),
            None,
        ));
        assert!(res.is_err());
    }

    #[test]
    fn cert_files_are_private_and_removed() {
        use std::os::unix::fs::PermissionsExt;
        let cert = CertAuth {
            private_key_openssh: zeroize::Zeroizing::new("KEY".to_string()),
            certificate_openssh: "CERT".to_string(),
        };
        let (dir, key, crt) = write_cert_files(&cert).expect("write");
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode();
        assert_eq!(mode(&key) & 0o077, 0, "key readable by others");
        assert_eq!(mode(dir.path()) & 0o077, 0, "dir readable by others");
        assert_eq!(std::fs::read_to_string(&crt).unwrap(), "CERT");
        let root = dir.path().to_path_buf();
        drop(dir);
        assert!(!root.exists());
    }
}
