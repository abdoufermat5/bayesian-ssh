use super::*;

#[test]
fn root_command_passes_the_script_as_one_quoted_argument() {
    for script in ["id", "echo 'a'; $(x) `y`", "x\ny", "'; touch PWNED; '"] {
        for mode in [SudoPassword::Fail, SudoPassword::Prompt] {
            let line = root_command(script, mode);
            sh_syntax_ok(&line);
            assert!(line.starts_with("sh -c '"));
            assert!(line.ends_with(match mode {
                SudoPassword::Prompt => " i",
                SudoPassword::Fail => " n",
            }));
            assert!(line.contains(&shell_quote(script)));
        }
    }
}

#[test]
fn root_command_runs_directly_as_root_and_asks_sudo_otherwise() {
    let tmp = tempfile::tempdir().unwrap();
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let log = tmp.path().join("sudo.log");
    // Not root, passwordless sudo available.
    fake_bin(&bin, "id", "echo 1000");
    fake_bin(
        &bin,
        "sudo",
        &format!(
            "echo \"sudo $*\" >> {}\nif [ \"$2\" = true ]; then exit 0; fi\nshift\nexec \"$@\"",
            log.display()
        ),
    );
    let (code, out, _) = run_script(
        &root_command("echo script-ran", SudoPassword::Fail),
        &bin,
        tmp.path(),
    );
    assert_eq!(code, 0);
    assert!(out.contains("script-ran"), "{out}");
    assert!(std::fs::read_to_string(&log).unwrap().contains("sudo -n"));

    // Not root, sudo wants a password.
    fake_bin(&bin, "sudo", "exit 1");
    let (code, _, err) = run_script(
        &root_command("echo nope", SudoPassword::Fail),
        &bin,
        tmp.path(),
    );
    assert_eq!(code, EXIT_SUDO_PASSWORD);
    assert!(err.contains("password"));

    // No sudo at all.
    std::fs::remove_file(bin.join("sudo")).unwrap();
    // Only the fake `id` and a `sh` are on PATH: the host's own sudo must stay out of sight.
    std::os::unix::fs::symlink("/bin/sh", bin.join("sh")).unwrap();
    let (code, _, _) = run_script_with_path(
        &root_command("echo nope", SudoPassword::Fail),
        &bin.display().to_string(),
        tmp.path(),
    );
    assert_eq!(code, EXIT_NO_SUDO);

    // Root: sudo is never touched.
    fake_bin(&bin, "id", "echo 0");
    let (code, out, _) = run_script(
        &root_command("echo as-root", SudoPassword::Fail),
        &bin,
        tmp.path(),
    );
    assert_eq!((code, out.trim()), (0, "as-root"));
}

// ---- fake executor, host checks ----

#[derive(Clone, Default)]
struct Host {
    reachable: bool,
    agent: bool,
    helper: bool,
    ca_trusted: bool,
    principals: bool,
    landlock: bool,
}

#[async_trait]
impl Executor for Host {
    async fn exec(
        &self,
        _: &Connection,
        command: &str,
        mode: ExecMode,
        _: ExecLimits,
    ) -> Result<ExecResult> {
        assert_eq!(mode, ExecMode::Plain);
        if !self.reachable {
            bail!("connection refused");
        }
        let ok = |s: &str| ExecResult {
            stdout: s.to_string(),
            stderr: String::new(),
            exit_code: Some(0),
            truncated: false,
            timed_out: false,
            duration_ms: 1,
        };
        let fail = |code: i32| ExecResult {
            stdout: String::new(),
            stderr: "nope".into(),
            exit_code: Some(code),
            truncated: false,
            timed_out: false,
            duration_ms: 1,
        };
        if command.contains("echo bssh-ok") {
            Ok(ok("bssh-ok\n"))
        } else if command.contains("getent passwd") {
            if self.agent {
                Ok(ok(
                    "bssh-agent:x:998:998::/var/lib/bssh-agent:/bin/sh\nbssh-agent systemd-journal adm\n",
                ))
            } else {
                Ok(fail(2))
            }
        } else if command.contains("bssh-yes") {
            Ok(ok(if self.helper { "bssh-yes\n" } else { "" }))
        } else if command.contains("bssh-ca-trusted") {
            let mut out = String::from(if self.ca_trusted {
                "bssh-ca-trusted\n"
            } else {
                "bssh-ca-untrusted\n"
            });
            if self.principals {
                out.push_str("bssh-principals-ok\n");
            }
            Ok(ok(&out))
        } else if command.contains("setpriv") && self.landlock {
            Ok(ok("bssh-jail-ok\nbssh-jail-readonly\n"))
        } else {
            Ok(fail(126))
        }
    }
}

#[tokio::test]
async fn report_for_a_fully_prepared_host() {
    let host = Host {
        reachable: true,
        agent: true,
        ca_trusted: true,
        principals: true,
        landlock: true,
        ..Host::default()
    };
    let r = check_host(&conn(), &host, Some(&ca_line())).await;
    assert!(r.reachable && r.agent_user);
    assert_eq!(r.agent_home.as_deref(), Some("/var/lib/bssh-agent"));
    assert_eq!(r.agent_groups, ["bssh-agent", "systemd-journal", "adm"]);
    assert_eq!(r.jail, JailKind::Landlock);
    assert_eq!(r.ca_trusted, Some(true));
    assert_eq!(r.principals_mapped, Some(true));
    assert_eq!(r.level(), "certificate-enforced");
    assert_eq!(
        r.enforcement,
        Enforcement {
            jail: JailKind::Landlock,
            certificates: true,
            agent_user: true
        }
    );
}

#[tokio::test]
async fn report_for_a_bare_host_is_client_enforced() {
    let host = Host {
        reachable: true,
        ..Host::default()
    };
    let r = check_host(&conn(), &host, None).await;
    assert!(r.reachable && !r.agent_user);
    assert_eq!(r.jail, JailKind::None);
    assert_eq!(r.ca_trusted, None, "no local CA, nothing to compare");
    assert_eq!(r.level(), "client-enforced");
    assert_eq!(r.enforcement, Enforcement::default());
}

#[tokio::test]
async fn untrusted_ca_means_no_certificate_enforcement() {
    let host = Host {
        reachable: true,
        agent: true,
        landlock: true,
        ..Host::default()
    };
    let r = check_host(&conn(), &host, Some(&ca_line())).await;
    assert_eq!(r.ca_trusted, Some(false));
    assert!(!r.enforcement.certificates);
    assert_eq!(r.level(), "jail-enforced");
}

#[tokio::test]
async fn unreachable_host_is_reported_not_raised() {
    let r = check_host(&conn(), &Host::default(), Some(&ca_line())).await;
    assert!(!r.reachable);
    assert!(
        r.error
            .as_deref()
            .unwrap_or_default()
            .contains("connection refused")
    );
}

#[test]
fn agent_user_output_parsing() {
    assert_eq!(
        parse_agent_user("bssh-agent:x:998:998:c:/var/lib/bssh-agent:/bin/sh\nbssh-agent adm\n"),
        Some((
            "/var/lib/bssh-agent".into(),
            vec!["bssh-agent".into(), "adm".into()]
        ))
    );
    assert_eq!(parse_agent_user("other:x:1:1::/home/o:/bin/sh\n"), None);
    assert_eq!(parse_agent_user("garbage"), None);
    assert_eq!(parse_agent_user(""), None);
}

#[test]
fn ca_check_script_quotes_the_key_and_parses() {
    sh_syntax_ok(&ca_check_script("AAAAC3+/="));
    let s = ca_check_script("AAA'; touch PWNED; '");
    sh_syntax_ok(&s);
    assert!(!s.contains("; touch PWNED; ;"));
}

// ---- sudoers suggestions ----

fn policy(profile: Profile, writes: &[&str]) -> Policy {
    Policy {
        profile,
        write_paths: writes.iter().map(|s| s.to_string()).collect(),
        ..Policy::default()
    }
}

#[test]
fn sudoers_lines_are_narrow_and_follow_the_write_paths() {
    let s = sudoers_suggestions(&policy(
        Profile::Operate,
        &["/etc/nginx/**", "/etc/systemd/system/**"],
    ));
    assert_eq!(s.len(), 2);
    assert_eq!(
        s[0].line,
        "bssh-agent ALL=(root) NOPASSWD: /usr/bin/systemctl reload nginx, \
         /usr/bin/systemctl restart nginx, /usr/sbin/nginx -t"
    );
    assert_eq!(
        s[1].line,
        "bssh-agent ALL=(root) NOPASSWD: /usr/bin/systemctl daemon-reload"
    );
    for sug in &s {
        assert!(
            !sug.line.contains("ALL=(ALL)") && !sug.line.contains(": ALL"),
            "{}",
            sug.line
        );
        assert!(!sug.line.contains('*'));
        assert!(!sug.why.is_empty());
    }
}

#[test]
fn observe_policies_and_unknown_paths_suggest_nothing() {
    assert!(sudoers_suggestions(&policy(Profile::Observe, &[])).is_empty());
    assert!(sudoers_suggestions(&policy(Profile::Operate, &[])).is_empty());
    assert!(sudoers_suggestions(&policy(Profile::Operate, &["/srv/app/**"])).is_empty());
    assert!(sudoers_suggestions(&policy(Profile::Operate, &["**/*.conf"])).is_empty());
}

#[test]
fn egress_note_does_not_promise_firewall_changes() {
    assert!(EGRESS_NOTE.contains("does not change firewalls"));
}
