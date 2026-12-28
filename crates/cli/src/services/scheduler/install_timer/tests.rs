use super::*;
use std::cell::RefCell;
use std::collections::VecDeque;

struct FakeRunner(
    RefCell<Vec<(String, Vec<String>)>>,
    RefCell<VecDeque<std::io::Result<CommandOutput>>>,
);

impl FakeRunner {
    fn new(results: Vec<std::io::Result<CommandOutput>>) -> Self {
        Self(RefCell::new(Vec::new()), RefCell::new(results.into()))
    }
    fn ok(n: usize) -> Self {
        let out = CommandOutput {
            success: true,
            status_code: Some(0),
            stdout: String::new(),
            stderr: String::new(),
        };
        Self::new((0..n).map(|_| Ok(out.clone())).collect())
    }
    fn fail(err: &str) -> std::io::Result<CommandOutput> {
        Ok(CommandOutput {
            success: false,
            status_code: Some(1),
            stdout: String::new(),
            stderr: err.into(),
        })
    }
    fn calls(&self) -> Vec<(String, Vec<String>)> {
        self.0.borrow().clone()
    }
}

impl TimerCommandRunner for FakeRunner {
    fn run(&self, prog: &str, args: &[&str]) -> std::io::Result<CommandOutput> {
        self.0
            .borrow_mut()
            .push((prog.into(), args.iter().map(|s| (*s).into()).collect()));
        self.1
            .borrow_mut()
            .pop_front()
            .unwrap_or_else(|| Err(std::io::Error::new(ErrorKind::NotFound, "missing")))
    }
}

#[test]
fn systemd_default_install_and_uninstall() {
    let tmp = tempfile::tempdir().unwrap();
    let (d, exe, r) = (
        tmp.path(),
        Some(Path::new("/usr/local/bin/bssh")),
        FakeRunner::ok(2),
    );
    let res = install_systemd_timer_in(d, exe, "default", false, &r).unwrap();
    assert_eq!(
        (res.backend, res.installed, res.unit_paths.len()),
        ("systemd", true, 2)
    );
    assert_eq!(r.calls()[0].1, ["--user", "daemon-reload"]);
    assert_eq!(
        r.calls()[1].1,
        ["--user", "enable", "--now", "bssh-scheduler.timer"]
    );

    let svc = std::fs::read_to_string(d.join("bssh-scheduler.service")).unwrap();
    let tmr = std::fs::read_to_string(d.join("bssh-scheduler.timer")).unwrap();
    assert!(
        svc.contains("Type=oneshot")
            && svc.contains("ExecStart=/usr/local/bin/bssh --env default schedule tick")
    );
    assert!(
        tmr.contains("OnCalendar=*-*-* *:*:00")
            && tmr.contains("Persistent=true")
            && tmr.contains("Unit=bssh-scheduler.service")
    );

    let ur = FakeRunner::ok(2);
    let un = install_systemd_timer_in(d, None, "default", true, &ur).unwrap();
    assert!(!un.installed && un.unit_paths.len() == 2);
    assert!(!d.join("bssh-scheduler.service").exists() && !d.join("bssh-scheduler.timer").exists());
    assert_eq!(
        ur.calls()[0].1,
        ["--user", "disable", "--now", "bssh-scheduler.timer"]
    );
}

#[test]
fn systemd_escapes_paths_and_env_names() {
    let tmp = tempfile::tempdir().unwrap();
    let exe = Path::new(r#"/opt/My "Bssh"\bin$1%n/bssh"#);
    let res = install_systemd_timer_in(
        tmp.path(),
        Some(exe),
        "prod 100% $team",
        false,
        &FakeRunner::ok(2),
    )
    .unwrap();
    let svc = std::fs::read_to_string(&res.unit_paths[0]).unwrap();
    assert!(svc.contains("Description=Bayesian SSH Scheduler (prod 100%% $team)"));
    assert!(svc.contains(
        r#"ExecStart="/opt/My \"Bssh\"\\bin$$1%%n/bssh" --env "prod 100%% $$team" schedule tick"#
    ));
}

#[test]
fn systemd_headless_graceful_and_clean_uninstall() {
    let tmp = tempfile::tempdir().unwrap();
    let (d, exe) = (tmp.path(), Some(Path::new("/usr/bin/bssh")));
    let res = install_systemd_timer_in(
        d,
        exe,
        "staging",
        false,
        &FakeRunner::new(vec![FakeRunner::fail("No medium found")]),
    )
    .unwrap();
    assert!(res.installed && res.unit_paths.len() == 2 && res.message.contains("No medium found"));
    assert!(d.join("bssh-scheduler-staging.timer").exists());

    let un = install_systemd_timer_in(d, None, "staging", true, &FakeRunner::new(vec![])).unwrap();
    assert!(!un.installed && un.unit_paths.len() == 2);
    assert!(
        !d.join("bssh-scheduler-staging.service").exists()
            && !d.join("bssh-scheduler-staging.timer").exists()
    );
    assert!(
        install_systemd_timer_in(d, None, "staging", true, &FakeRunner::ok(1))
            .unwrap()
            .unit_paths
            .is_empty()
    );
}

#[test]
fn launchd_plist_xml_escaping_and_uninstall() {
    let tmp = tempfile::tempdir().unwrap();
    let (d, exe, env) = (
        tmp.path(),
        Path::new("/Applications/Bssh & Tools <1>/\"bin\"/'bssh'"),
        "dev&qa<1>\"'",
    );
    let r = FakeRunner::ok(1);
    let res = install_launchd_timer_in(d, Some(exe), env, false, &r).unwrap();
    assert_eq!(
        (res.backend, res.installed, res.unit_paths.len()),
        ("launchd", true, 1)
    );
    assert_eq!(
        (r.calls()[0].0.as_str(), &r.calls()[0].1[..2]),
        ("launchctl", &["load".into(), "-w".into()][..])
    );

    let plist = std::fs::read_to_string(&res.unit_paths[0]).unwrap();
    assert!(plist.contains("<key>StartInterval</key>\n  <integer>60</integer>"));
    assert!(plist.contains(
        "<string>/Applications/Bssh &amp; Tools &lt;1&gt;/&quot;bin&quot;/&apos;bssh&apos;</string>"
    ));
    assert!(plist.contains("<string>dev&amp;qa&lt;1&gt;&quot;&apos;</string>"));

    let un = install_launchd_timer_in(d, None, env, true, &FakeRunner::new(vec![])).unwrap();
    assert!(!un.installed && un.unit_paths.len() == 1 && !res.unit_paths[0].exists());
    assert!(un.message.contains("launchctl unavailable"));
}

#[test]
fn rejects_invalid_env_names() {
    let tmp = tempfile::tempdir().unwrap();
    let r = FakeRunner::ok(0);
    for bad in ["", "../etc", "a/b", ".hidden"] {
        assert!(render_systemd_timer(bad).is_err());
        assert!(render_launchd_plist(Path::new("/usr/bin/bssh"), bad).is_err());
        assert!(install_systemd_timer_in(tmp.path(), None, bad, true, &r).is_err());
    }
}
