use super::*;

#[test]
fn landlock_script_has_the_expected_shape() {
    let spec = JailSpec {
        read_paths: vec!["/var/log/**".into(), "/etc/**".into()],
        deny_paths: Vec::new(),
    };
    let script = landlock_script(&spec);
    assert!(script.contains("--landlock-access fs"));
    assert!(script.contains("--landlock-access net"));
    assert!(script.contains("path-beneath:execute,read-file,read-dir:$p"));
    assert!(script.contains("'/var/log'") && script.contains("'/etc'"));
    assert!(
        script.contains("/usr") && script.contains("/proc") && script.contains("/etc/ld.so.cache")
    );
    assert!(script.contains(HELPER_REL_PATH));
    assert!(script.contains(&format!("exit {EXIT_NO_JAIL}")));
    // Writes are never granted except to /dev/null.
    assert_eq!(script.matches("write-file").count(), 1, "{script}");
    assert!(script.contains(":/dev/null"));
}

#[test]
fn adversarial_commands_arrive_intact_and_never_run_outside() {
    for kind in [JailKind::Landlock, JailKind::Bubblewrap] {
        let fake = FakeBin::new(true);
        let work = tempfile::tempdir().unwrap();
        for input in adversarial() {
            // A command that prints `input`: round-trips through both quoting layers.
            let cmd = format!("printf %s {}", shell_quote(&input));
            let wrapped = wrap(kind, &["/var/log/**".into()], &cmd).unwrap();
            let (out, err, code) = fake.run(&wrapped, work.path());
            assert_eq!(code, Some(0), "{kind:?} {input:?}: {err}");
            assert_eq!(out, input, "{kind:?}");
        }
        assert!(
            !work.path().join("PWNED").exists(),
            "{kind:?}: something ran unquoted"
        );
    }
}

#[test]
fn hostile_command_text_cannot_break_out_of_the_wrapper() {
    for kind in [JailKind::Landlock, JailKind::Bubblewrap] {
        let fake = FakeBin::new(true);
        let work = tempfile::tempdir().unwrap();
        for cmd in [
            "x'; touch PWNED; echo '",
            "'; touch PWNED; '",
            "\"; touch PWNED; \"",
            "x\ntouch PWNED_NL",
        ] {
            // These are just (odd) commands for the inner `sh -c`. What matters is that
            // the *outer* shell never sees the text as code: run it with the inner shell
            // neutralised, by counting how the fake jail was invoked.
            let wrapped = wrap(kind, &[], &format!("echo {}", shell_quote(cmd))).unwrap();
            let (out, _, code) = fake.run(&wrapped, work.path());
            assert_eq!(code, Some(0));
            assert_eq!(out.trim_end_matches('\n'), cmd);
        }
        assert!(!work.path().join("PWNED").exists());
        assert!(!work.path().join("PWNED_NL").exists());
    }
}

#[test]
fn hostile_paths_cannot_break_out_either() {
    let fake = FakeBin::new(true);
    let work = tempfile::tempdir().unwrap();
    let evil = "/x'; touch PWNED; echo '".to_string();
    for kind in [JailKind::Landlock, JailKind::Bubblewrap] {
        let spec = JailSpec {
            read_paths: vec![format!("{evil}/**")],
            deny_paths: vec![evil.clone()],
        };
        let wrapped = wrap_with(kind, &spec, "echo fine").unwrap();
        let (out, err, code) = fake.run(&wrapped, work.path());
        assert_eq!(code, Some(0), "{err}");
        assert_eq!(out, "fine\n");
    }
    assert!(!work.path().join("PWNED").exists());
}

#[test]
fn landlock_adds_net_only_when_supported() {
    let work = tempfile::tempdir().unwrap();
    for net in [true, false] {
        let fake = FakeBin::new(net);
        let wrapped = wrap(JailKind::Landlock, &["/var/log/**".into()], "echo hi").unwrap();
        let (out, err, code) = fake.run(&wrapped, work.path());
        assert_eq!((code, out.as_str()), (Some(0), "hi\n"), "net={net}: {err}");
        let calls = fake.logged("setpriv");
        let real: Vec<&str> = calls
            .lines()
            .filter(|l| l.contains("landlock-rule"))
            .collect();
        assert_eq!(real.len(), 1, "{calls}");
        assert_eq!(real[0].contains("--landlock-access net"), net, "{real:?}");
        assert!(real[0].contains("--landlock-access fs"));
        assert!(
            real[0].contains("path-beneath:execute,read-file,read-dir:/usr"),
            "{real:?}"
        );
        assert!(real[0].contains(":/var/log") || !Path::new("/var/log").exists());
        assert!(real[0].ends_with("-- sh -c echo hi"), "{real:?}");
    }
}

#[test]
fn landlock_without_setpriv_support_or_helper_refuses_to_run() {
    // `setpriv` that doesn't know Landlock (util-linux < 2.40) and no helper.
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("setpriv");
    std::fs::write(&p, "#!/bin/sh\nexit 1\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let work = tempfile::tempdir().unwrap();
    let wrapped = wrap(JailKind::Landlock, &[], "touch SHOULD_NOT_RUN").unwrap();
    let out = Command::new("sh")
        .arg("-c")
        .arg(&wrapped)
        .current_dir(work.path())
        .env("PATH", format!("{}:/usr/bin:/bin", dir.path().display()))
        .env("HOME", work.path())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(EXIT_NO_JAIL));
    assert!(String::from_utf8_lossy(&out.stderr).contains("no read-only jail"));
    assert!(!work.path().join("SHOULD_NOT_RUN").exists());
}

#[test]
fn landlock_falls_back_to_the_helper_when_present() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("setpriv");
    std::fs::write(&p, "#!/bin/sh\nexit 1\n").unwrap();
    let home = tempfile::tempdir().unwrap();
    let bin = home.path().join(".local/bin");
    std::fs::create_dir_all(&bin).unwrap();
    let helper = bin.join("bssh-jail");
    std::fs::write(
        &helper,
        "#!/bin/sh\nfor a in \"$@\"; do echo \"$a\"; done > \"$HOME/helper.args\"\n\
         while [ \"$1\" != -- ]; do shift; done; shift\nexec sh -c \"$1\"\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for f in [&p, &helper] {
            std::fs::set_permissions(f, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    let wrapped = wrap(
        JailKind::Landlock,
        &["/var/log/**".into()],
        "echo via-helper",
    )
    .unwrap();
    let out = Command::new("sh")
        .arg("-c")
        .arg(&wrapped)
        .env("PATH", format!("{}:/usr/bin:/bin", dir.path().display()))
        .env("HOME", home.path())
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "via-helper\n");
    let args = std::fs::read_to_string(home.path().join("helper.args")).unwrap();
    assert_eq!(args, "--read\n/var/log\n--\necho via-helper\n");
}

// ---- probe ----
