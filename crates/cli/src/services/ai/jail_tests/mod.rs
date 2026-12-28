use super::*;
use crate::services::ai::types::ExecResult;
use async_trait::async_trait;
use std::path::Path;
use std::process::Command;

/// Split a command line the way a POSIX shell would, for strings made only of
/// single-quoted and bare words (what `wrap` must produce). `None` if anything else.
fn split_single_quoted(s: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                in_word = true;
                loop {
                    match chars.next()? {
                        '\'' => break,
                        ch => cur.push(ch),
                    }
                }
            }
            '\\' if chars.peek() == Some(&'\'') => {
                // `\'` between quoted parts is a literal quote.
                chars.next();
                in_word = true;
                cur.push('\'');
            }
            ' ' => {
                if in_word {
                    words.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            c if c.is_ascii_alphanumeric() || c == '-' || c == '_' => {
                in_word = true;
                cur.push(c);
            }
            _ => return None,
        }
    }
    if in_word {
        words.push(cur);
    }
    Some(words)
}

fn adversarial() -> Vec<String> {
    [
        "",
        "id",
        "'",
        "''",
        "'; touch PWNED; '",
        "x'; touch PWNED #",
        "\"; touch PWNED; \"",
        "$(touch PWNED)",
        "`touch PWNED`",
        "a\nb\nc",
        "echo 'hi' && echo \"there\"",
        "\\'; touch PWNED; \\'",
        "'\\''",
        "a\\",
        "\\",
        "; touch PWNED",
        "| touch PWNED",
        "& touch PWNED",
        "> PWNED",
        "$HOME ${HOME} $0 $1 $@ $*",
        "~root *",
        "é ü 日本語 🦀",
        "tab\there",
        "!!",
        "-n",
        "--landlock-rule path-beneath:write-file:/",
        "'\"'\"'",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

#[test]
fn tagged_probe_markers_identify_the_jail() {
    use JailKind::{Bubblewrap, Landlock};
    let landlock = "bssh-jail-landlock-ok\nbssh-jail-landlock-readonly\n";
    let bubblewrap = "bssh-jail-bubblewrap-ok\nbssh-jail-bubblewrap-readonly\n";
    assert!(tagged_trial_works(landlock, Landlock));
    assert!(!tagged_trial_works(landlock, Bubblewrap));
    assert!(tagged_trial_works(bubblewrap, Bubblewrap));
    // A jail that let the trial write is not a jail.
    let writable = "bssh-jail-landlock-ok\nbssh-jail-landlock-writable\n";
    assert!(!tagged_trial_works(writable, Landlock));
    // The trial never ran (no util-linux support): no marker.
    assert!(!tagged_trial_works("", Landlock));
}

#[test]
fn quote_round_trips_through_a_shell_tokenizer() {
    for input in adversarial() {
        let q = shell_quote(&input);
        let words = split_single_quoted(&q).expect("only single-quoted text");
        assert_eq!(words, vec![input.clone()], "quote of {input:?}");
    }
}

#[test]
fn wrapped_command_is_exactly_five_shell_words() {
    for kind in [JailKind::Landlock, JailKind::Bubblewrap] {
        for cmd in adversarial() {
            let spec = JailSpec {
                read_paths: vec![
                    "/var/log/**".into(),
                    "/srv/it's/**".into(),
                    "/a b/**".into(),
                ],
                deny_paths: vec!["/etc/sha'dow".into(), "/root/.ssh".into()],
            };
            let wrapped = wrap_with(kind, &spec, &cmd).expect("wrap");
            let words = split_single_quoted(&wrapped)
                .unwrap_or_else(|| panic!("not plain quoted words: {wrapped}"));
            assert_eq!(words.len(), 5, "{wrapped}");
            assert_eq!(&words[..2], ["sh", "-c"]);
            assert_eq!(words[3], "bssh-jail");
            assert_eq!(words[4], cmd, "the command must arrive untouched");
            assert!(!words[2].contains("PWNED"));
        }
    }
}

#[test]
fn none_and_nul_are_errors() {
    assert!(wrap(JailKind::None, &[], "id").is_err());
    assert!(wrap(JailKind::Landlock, &[], "a\0b").is_err());
    assert!(wrap(JailKind::Bubblewrap, &[], "a\0b").is_err());
}

#[test]
fn read_root_cuts_globs_and_refuses_relative_paths() {
    assert_eq!(read_root("/var/log/**").as_deref(), Some("/var/log"));
    assert_eq!(read_root("/etc/**").as_deref(), Some("/etc"));
    assert_eq!(read_root("/srv/app/*.conf").as_deref(), Some("/srv/app"));
    assert_eq!(
        read_root("/etc/nginx/nginx.conf").as_deref(),
        Some("/etc/nginx/nginx.conf")
    );
    assert_eq!(read_root("/var//log/").as_deref(), Some("/var/log"));
    assert_eq!(read_root("/**").as_deref(), Some("/"));
    assert_eq!(read_root("**/*.log"), None);
    assert_eq!(read_root("var/log"), None);
    assert_eq!(read_root("/var/../etc"), None);
    assert_eq!(read_root(""), None);
}

#[test]
fn only_literal_deny_paths_are_masked() {
    assert_eq!(literal_path("/etc/shadow").as_deref(), Some("/etc/shadow"));
    assert_eq!(literal_path("/root/.ssh/").as_deref(), Some("/root/.ssh"));
    assert_eq!(literal_path("**/*.key"), None);
    assert_eq!(literal_path("/home/*/.ssh"), None);
    assert_eq!(literal_path("/"), None);
}

/// `bwrap` and `setpriv` stand-ins on PATH: they record their arguments, drop the
/// jail options and exec what follows, so the shell layer runs for real.
struct FakeBin {
    dir: tempfile::TempDir,
}

impl FakeBin {
    fn new(landlock_net: bool) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = dir.path().join("calls.log");
        let bwrap = format!(
            "#!/bin/sh\nfor a in \"$@\"; do echo \"$a\" >> {log}.bwrap; done\n\
             while [ \"$1\" != \"--\" ]; do shift; done\nshift\nexec \"$@\"\n",
            log = log.display()
        );
        // `--landlock-access net` fails like an old kernel when !landlock_net.
        let setpriv = format!(
            "#!/bin/sh\necho \"$*\" >> {log}.setpriv\n\
             if [ \"$#\" -eq 3 ] && [ \"$2\" = fs ]; then exit 126; fi\n\
             if [ \"$2\" = net ] && [ \"{net}\" = no ]; then exit 1; fi\n\
             while [ \"$1\" = --landlock-access ] || [ \"$1\" = --landlock-rule ]; do shift 2; done\n\
             [ \"$1\" = -- ] && shift\nexec \"$@\"\n",
            log = log.display(),
            net = if landlock_net { "yes" } else { "no" }
        );
        for (name, body) in [("bwrap", bwrap), ("setpriv", setpriv)] {
            let p = dir.path().join(name);
            std::fs::write(&p, body).expect("write fake");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755))
                    .expect("chmod");
            }
        }
        Self { dir }
    }

    fn run(&self, line: &str, cwd: &Path) -> (String, String, Option<i32>) {
        let path = format!(
            "{}:{}",
            self.dir.path().display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let out = Command::new("sh")
            .arg("-c")
            .arg(line)
            .current_dir(cwd)
            .env("PATH", path)
            .env("HOME", cwd)
            .output()
            .expect("run sh");
        (
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
            out.status.code(),
        )
    }

    fn logged(&self, which: &str) -> String {
        std::fs::read_to_string(self.dir.path().join(format!("calls.log.{which}")))
            .unwrap_or_default()
    }
}

mod bwrap;
mod landlock;
