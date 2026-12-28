use super::*;

#[test]
fn bubblewrap_script_matches_the_documented_flags() {
    let script = bubblewrap_script(&JailSpec::default());
    assert!(script.contains(
        "--ro-bind / / --dev /dev --proc /proc --tmpfs /tmp --unshare-net --unshare-ipc \
         --die-with-parent --new-session"
    ));
    assert!(script.contains("exec bwrap \"$@\" -- sh -c \"$c\""));
    assert!(!script.contains("for m in"));
    let masked = bubblewrap_script(&JailSpec {
        read_paths: Vec::new(),
        deny_paths: vec!["/etc/shadow".into(), "**/*.key".into()],
    });
    assert!(masked.contains("'/etc/shadow'"));
    assert!(!masked.contains("*.key"));
}

// ---- run the real wrapper strings under a real `sh`, with fake jail binaries ----

#[test]
fn bubblewrap_gets_the_documented_arguments() {
    let fake = FakeBin::new(true);
    let work = tempfile::tempdir().unwrap();
    let deny_dir = work.path().join("secret");
    std::fs::create_dir(&deny_dir).unwrap();
    let deny_file = work.path().join("key.pem");
    std::fs::write(&deny_file, "x").unwrap();
    let spec = JailSpec {
        read_paths: Vec::new(),
        deny_paths: vec![
            deny_dir.display().to_string(),
            deny_file.display().to_string(),
            work.path().join("missing").display().to_string(),
        ],
    };
    let wrapped = wrap_with(JailKind::Bubblewrap, &spec, "echo hi").unwrap();
    let (out, err, code) = fake.run(&wrapped, work.path());
    assert_eq!((code, out.as_str()), (Some(0), "hi\n"), "{err}");
    let args: Vec<String> = fake.logged("bwrap").lines().map(String::from).collect();
    let fixed = [
        "--ro-bind",
        "/",
        "/",
        "--dev",
        "/dev",
        "--proc",
        "/proc",
        "--tmpfs",
        "/tmp",
        "--unshare-net",
        "--unshare-ipc",
        "--die-with-parent",
        "--new-session",
    ];
    assert_eq!(&args[..fixed.len()], fixed);
    let d = deny_dir.display().to_string();
    let f = deny_file.display().to_string();
    let tail = &args[fixed.len()..];
    assert!(
        tail.windows(2).any(|w| w == ["--tmpfs", d.as_str()]),
        "{tail:?}"
    );
    assert!(
        tail.windows(3)
            .any(|w| w == ["--ro-bind", "/dev/null", f.as_str()]),
        "{tail:?}"
    );
    assert!(!tail.iter().any(|a| a.ends_with("missing")), "{tail:?}");
}

/// An executor that answers jail trial commands like a host with the given jails.
struct FakeHost {
    landlock: Trial,
    bwrap: Trial,
}

#[derive(Clone, Copy)]
enum Trial {
    Missing,
    Works,
    NotEnforcing,
}

#[async_trait]
impl Executor for FakeHost {
    async fn exec(
        &self,
        _conn: &Connection,
        command: &str,
        mode: ExecMode,
        _limits: ExecLimits,
    ) -> anyhow::Result<ExecResult> {
        assert_eq!(mode, ExecMode::Plain, "probes run as the connection user");
        let trial = if command.contains("exec bwrap") {
            self.bwrap
        } else if command.contains("setpriv") {
            self.landlock
        } else {
            panic!("unexpected probe command: {command}");
        };
        let (stdout, code) = match trial {
            Trial::Missing => (String::new(), 126),
            Trial::Works => (format!("{OK_MARKER}\n{READONLY_MARKER}\n"), 0),
            Trial::NotEnforcing => (format!("{OK_MARKER}\n{WRITABLE_MARKER}\n"), 0),
        };
        Ok(ExecResult {
            stdout,
            stderr: String::new(),
            exit_code: Some(code),
            truncated: false,
            timed_out: false,
            duration_ms: 1,
        })
    }
}

fn conn() -> Connection {
    Connection::new("web".into(), "web.test".into(), "ops".into(), 22)
}

async fn probed(landlock: Trial, bwrap: Trial) -> JailKind {
    probe(&conn(), &FakeHost { landlock, bwrap })
        .await
        .expect("probe")
}

#[tokio::test]
async fn probe_prefers_landlock_then_bubblewrap_then_none() {
    use Trial::*;
    assert_eq!(probed(Works, Works).await, JailKind::Landlock);
    assert_eq!(probed(Works, Missing).await, JailKind::Landlock);
    assert_eq!(probed(Missing, Works).await, JailKind::Bubblewrap);
    assert_eq!(probed(Missing, Missing).await, JailKind::None);
}

#[tokio::test]
async fn probe_rejects_a_jail_that_does_not_enforce() {
    use Trial::*;
    assert_eq!(probed(NotEnforcing, Works).await, JailKind::Bubblewrap);
    assert_eq!(probed(NotEnforcing, NotEnforcing).await, JailKind::None);
}

#[tokio::test]
async fn probe_surfaces_transport_errors() {
    struct Down;
    #[async_trait]
    impl Executor for Down {
        async fn exec(
            &self,
            _: &Connection,
            _: &str,
            _: ExecMode,
            _: ExecLimits,
        ) -> anyhow::Result<ExecResult> {
            anyhow::bail!("connection refused")
        }
    }
    let err = probe(&conn(), &Down).await.unwrap_err();
    assert!(err.to_string().contains("connection refused"));
}

#[test]
fn trial_command_is_harmless_where_the_jail_holds() {
    // Outside any jail the trial really creates and removes a file, then says so.
    let out = Command::new("sh")
        .arg("-c")
        .arg(trial_command())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains(OK_MARKER));
    assert!(text.contains(WRITABLE_MARKER) ^ text.contains(READONLY_MARKER));
}
