use super::check::{ca_check_script, parse_agent_user};
use super::scripts::{agent_user_script_in, trust_script_in};
use super::*;
use crate::models::Connection;
use crate::services::ai::jail::shell_quote;
use crate::services::ai::types::{
    Enforcement, ExecLimits, ExecMode, ExecResult, Executor, JailKind, Policy, Profile,
};
use anyhow::{Result, bail};
use async_trait::async_trait;
use std::path::Path;
use std::process::Command;
use std::process::Stdio;

fn conn() -> Connection {
    Connection::new("web".into(), "web.test".into(), "ops".into(), 22)
}

fn ca_line() -> String {
    // Any valid-looking key line; the script only treats it as quoted text.
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIHgGJ3W9P2bVx2w0n6sYhR3m7f1QzY9Y6c2uPq8dJvLk bssh-ai-ca@laptop"
        .to_string()
}

fn sh_syntax_ok(script: &str) {
    let mut child = Command::new("sh")
        .arg("-n")
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(script.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn fake_bin(dir: &Path, name: &str, body: &str) {
    let p = dir.join(name);
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

fn run_script(script: &str, bin: &Path, cwd: &Path) -> (i32, String, String) {
    run_script_with_path(script, &format!("{}:/usr/bin:/bin", bin.display()), cwd)
}

fn run_script_with_path(script: &str, path: &str, cwd: &Path) -> (i32, String, String) {
    let out = Command::new("/bin/sh")
        .arg("-c")
        .arg(script)
        .current_dir(cwd)
        .env("PATH", path)
        .output()
        .unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

// ---- setup script ----

#[test]
fn agent_script_has_the_documented_effects_and_nothing_more() {
    let s = agent_user_script();
    sh_syntax_ok(&s);
    assert!(s.contains("useradd --system --create-home"));
    assert!(s.contains("--shell /bin/sh"));
    assert!(s.contains(&shell_quote(AGENT_HOME)));
    assert!(s.contains("usermod -p '*'"));
    assert!(s.contains("systemd-journal adm"));
    assert!(s.contains("$H/.local/bin") && s.contains("$H/backups"));
    for forbidden in [
        "sudoers",
        "visudo",
        "iptables",
        "nft ",
        "ufw",
        "firewall-cmd",
        "passwd -d",
    ] {
        assert!(!s.contains(forbidden), "setup must not touch {forbidden}");
    }
}

#[test]
fn agent_script_runs_against_fake_tools() {
    let tmp = tempfile::tempdir().unwrap();
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let home = tmp.path().join("home");
    let log = tmp.path().join("calls.log");
    let l = log.display();
    fake_bin(
        &bin,
        "id",
        "case \"$1\" in -gn) echo bssh-agent;; *) exit 1;; esac",
    );
    fake_bin(
        &bin,
        "useradd",
        &format!("echo \"useradd $*\" >> {l}; mkdir -p \"$4\""),
    );
    fake_bin(&bin, "usermod", &format!("echo \"usermod $*\" >> {l}"));
    fake_bin(
        &bin,
        "getent",
        &format!(
            "if [ \"$1\" = group ]; then [ \"$2\" = systemd-journal ]; \
             else echo 'bssh-agent:x:998:998::{}:/bin/sh'; fi",
            home.display()
        ),
    );
    fake_bin(&bin, "chown", &format!("echo \"chown $*\" >> {l}"));
    let (code, out, err) = run_script(
        &agent_user_script_in(&home.display().to_string()),
        &bin,
        tmp.path(),
    );
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("created user bssh-agent"));
    let calls = std::fs::read_to_string(&log).unwrap();
    assert!(calls.contains(&format!(
        "useradd --system --create-home --home-dir {}",
        home.display()
    )));
    assert!(calls.contains("usermod -p * bssh-agent"));
    assert!(calls.contains("usermod -a -G systemd-journal bssh-agent"));
    assert!(
        !calls.contains("usermod -a -G adm"),
        "adm does not exist on this fake host"
    );
    assert!(home.join(".local/bin").is_dir() && home.join("backups").is_dir());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&home), 0o700);
        assert_eq!(mode(&home.join(".local/bin")), 0o755);
    }
}

#[test]
fn agent_script_leaves_an_existing_user_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let log = tmp.path().join("calls.log");
    let l = log.display();
    fake_bin(
        &bin,
        "id",
        "case \"$1\" in -gn) echo bssh-agent;; *) exit 0;; esac",
    );
    fake_bin(&bin, "useradd", &format!("echo useradd >> {l}"));
    fake_bin(&bin, "usermod", &format!("echo \"usermod $*\" >> {l}"));
    fake_bin(
        &bin,
        "getent",
        &format!(
            "if [ \"$1\" = group ]; then exit 1; else echo 'bssh-agent:x:998:998::{}:/bin/sh'; fi",
            home.display()
        ),
    );
    fake_bin(&bin, "chown", "true");
    let (code, out, err) = run_script(
        &agent_user_script_in(&home.display().to_string()),
        &bin,
        tmp.path(),
    );
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("already exists"));
    assert!(!log.exists(), "no useradd/usermod when nothing is missing");
    assert!(home.join(".local/bin").is_dir());
}

// ---- trust script ----

#[test]
fn trust_script_rejects_anything_but_a_plain_key_line() {
    assert!(trust_script("").is_err());
    assert!(trust_script("ssh-ed25519").is_err());
    assert!(trust_script("ssh-ed25519 AAAA'; rm -rf / #").is_err());
    assert!(trust_script("ssh-ed25519 AAAA\nssh-ed25519 BBBB").is_err());
    assert!(trust_script("echo AAAA").is_err());
    let ok = trust_script(&ca_line()).unwrap();
    sh_syntax_ok(&ok);
    assert!(ok.contains("TrustedUserCAKeys"));
    assert!(ok.contains("AuthorizedPrincipalsFile"));
    assert!(ok.contains("Match User bssh-agent"));
    assert!(ok.contains("\"$SSHD\" -t"));
    assert!(ok.contains("systemctl reload sshd"));
}

/// A scratch `/etc/ssh` plus fake `sshd` and `systemctl`.
struct SshBox {
    tmp: tempfile::TempDir,
}

impl SshBox {
    fn new(sshd_t_ok: bool, trusted_ca: Option<&str>, config: &str) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("bin")).unwrap();
        std::fs::create_dir(tmp.path().join("ssh")).unwrap();
        std::fs::write(tmp.path().join("ssh/sshd_config"), config).unwrap();
        let t = match trusted_ca {
            Some(path) => format!("echo 'trustedusercakeys {path}'"),
            None => "echo 'trustedusercakeys none'".to_string(),
        };
        fake_bin(
            &tmp.path().join("bin"),
            "sshd",
            &format!(
                "if [ \"$1\" = -T ]; then echo 'port 22'; {t}; exit 0; fi\n\
                 {}",
                if sshd_t_ok {
                    "exit 0"
                } else {
                    "echo 'bad config' >&2; exit 255"
                }
            ),
        );
        fake_bin(
            &tmp.path().join("bin"),
            "systemctl",
            &format!(
                "echo \"systemctl $*\" >> {}/systemctl.log",
                tmp.path().display()
            ),
        );
        Self { tmp }
    }

    fn ssh(&self) -> String {
        self.tmp.path().join("ssh").display().to_string()
    }

    fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.tmp.path().join("ssh").join(rel)).unwrap_or_default()
    }

    fn run(&self) -> (i32, String, String) {
        let script = trust_script_in(&ca_line(), &self.ssh()).unwrap();
        run_script(&script, &self.tmp.path().join("bin"), self.tmp.path())
    }
}

#[test]
fn trust_installs_the_ca_principals_and_reloads() {
    let b = SshBox::new(true, None, "Port 22\nPermitRootLogin no\n");
    let (code, out, err) = b.run();
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("sshd reloaded"));
    assert_eq!(b.read("bssh_ai_ca.pub"), format!("{}\n", ca_line()));
    assert_eq!(b.read("bssh_ai_principals/bssh-agent"), "bssh-agent\n");
    let cfg = b.read("sshd_config");
    assert!(
        cfg.contains("Port 22\nPermitRootLogin no\n"),
        "existing settings are kept"
    );
    let block = cfg.split("# bssh-ai begin").nth(1).expect("our block");
    assert!(block.contains("Match User bssh-agent"));
    assert!(block.contains(&format!("TrustedUserCAKeys {}/bssh_ai_ca.pub", b.ssh())));
    assert!(block.contains(&format!(
        "AuthorizedPrincipalsFile {}/bssh_ai_principals/%u",
        b.ssh()
    )));
    assert!(
        cfg.trim_end().ends_with("# bssh-ai end"),
        "the Match block is the last thing in sshd_config"
    );
    let reload = std::fs::read_to_string(b.tmp.path().join("systemctl.log")).unwrap();
    assert!(reload.contains("systemctl reload sshd"));
}

#[test]
fn trust_is_idempotent() {
    let b = SshBox::new(
        true,
        None,
        "Include /etc/ssh/sshd_config.d/*.conf\nPort 22\n",
    );
    assert_eq!(b.run().0, 0);
    let cfg1 = b.read("sshd_config");
    let ca1 = b.read("bssh_ai_ca.pub");
    assert_eq!(b.run().0, 0);
    assert_eq!(
        b.read("sshd_config"),
        cfg1,
        "no duplicate blocks or includes"
    );
    assert_eq!(b.read("bssh_ai_ca.pub"), ca1, "key is not appended twice");
    assert_eq!(
        cfg1.matches("Include").count(),
        1,
        "an existing Include is reused"
    );
}

#[test]
fn trust_rolls_back_when_sshd_rejects_the_config() {
    let original = "Port 22\n";
    let b = SshBox::new(false, None, original);
    let (code, _, err) = b.run();
    assert_eq!(code, 1);
    assert!(err.contains("restoring the previous"), "{err}");
    assert_eq!(b.read("sshd_config"), original);
    assert!(!b.tmp.path().join("ssh/bssh_ai_ca.pub").exists());
    assert!(
        !b.tmp
            .path()
            .join("ssh/sshd_config.d/50-bssh-ai.conf")
            .exists()
    );
    assert!(
        !b.tmp.path().join("systemctl.log").exists(),
        "no reload after a failed check"
    );
}

#[test]
fn trust_joins_an_existing_ca_file_instead_of_replacing_it() {
    let tmp_ca = tempfile::tempdir().unwrap();
    let company = tmp_ca.path().join("company_ca.pub");
    std::fs::write(&company, "ssh-ed25519 AAAAcompanyca company\n").unwrap();
    let b = SshBox::new(true, Some(&company.display().to_string()), "Port 22\n");
    let (code, _, err) = b.run();
    assert_eq!(code, 0, "{err}");
    let ca_file = std::fs::read_to_string(&company).unwrap();
    assert!(ca_file.starts_with("ssh-ed25519 AAAAcompanyca company\n"));
    assert!(ca_file.contains(&ca_line()));
    assert!(
        !b.ssh().is_empty()
            && !b
                .tmp
                .path()
                .join("ssh/sshd_config.d/50-bssh-ai.conf")
                .exists(),
        "no second TrustedUserCAKeys directive"
    );
    assert!(b.read("sshd_config").contains("Match User bssh-agent"));
}

#[test]
fn failed_check_restores_a_shared_ca_file() {
    let tmp_ca = tempfile::tempdir().unwrap();
    let company = tmp_ca.path().join("company_ca.pub");
    std::fs::write(&company, "ssh-ed25519 AAAAcompanyca company\n").unwrap();
    let b = SshBox::new(false, Some(&company.display().to_string()), "Port 22\n");
    assert_eq!(b.run().0, 1);
    assert_eq!(
        std::fs::read_to_string(&company).unwrap(),
        "ssh-ed25519 AAAAcompanyca company\n"
    );
    assert_eq!(b.read("sshd_config"), "Port 22\n");
}

// ---- root wrapper ----

mod cases;
