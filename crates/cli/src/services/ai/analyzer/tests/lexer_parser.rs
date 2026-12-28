use super::*;

#[test]
fn deny_patterns_match_the_ast() {
    let denied = ["rm -rf /", "mkfs *", "dd of=/dev/*", "iptables -F"];
    let hit = |cmd: &str| {
        let a = analyze(cmd);
        denied.iter().any(|p| matches_deny(p, &a))
    };
    for cmd in [
        "rm -rf /",
        "rm -fr /",
        "rm -r -f /",
        "sudo rm -rf /",
        "r''m -rf /",
        "/bin/rm -rf /",
        "rm -rf /*",
        "rm --recursive --force /",
        "rm -rf --no-preserve-root /",
        "rm -rf / --no-preserve-root",
        "rm -Rf /",
        "bash -c 'rm -rf /'",
        "ls; rm -rf /",
        "echo $(rm -rf /)",
        "mkfs.ext4 /dev/sda1",
        "mkfs /dev/sda",
        "sudo mkfs.xfs /dev/vdb",
        "dd if=/dev/zero of=/dev/sda bs=1M",
        "iptables -F",
        "iptables -F INPUT",
        "sudo iptables -t nat -F",
        "find . -exec rm -rf / \\;",
        "xargs rm -rf /",
    ] {
        assert!(hit(cmd), "{cmd:?} should match a deny entry");
    }
    for cmd in [
        "rm -rf /tmp/x",
        "rm -rf ./x",
        "rm file",
        "rm -r /",
        "dd if=a of=/tmp/x",
        "iptables -L",
        "ls",
        "echo rm -rf /",
        "cat /etc/mkfs",
    ] {
        assert!(!hit(cmd), "{cmd:?} should not match a deny entry");
    }
}

#[test]
fn deny_pattern_forms() {
    let a = analyze("systemctl stop sshd");
    assert!(matches_deny("systemctl stop sshd", &a));
    assert!(matches_deny("systemctl stop *", &a));
    assert!(!matches_deny("systemctl restart sshd", &a));
    assert!(!matches_deny("systemctl stop nginx", &a));
    assert!(!matches_deny("", &a));

    let g = analyze("git push origin main --force");
    assert!(matches_deny("git push --force", &g));
    assert!(!matches_deny("git push --force", &analyze("git push")));

    let s = analyze("sudo ls");
    assert!(matches_deny("sudo *", &s));
    assert!(matches_deny("sudo ls", &s));
    assert!(!matches_deny("sudo *", &analyze("ls")));

    // positionals keep their order
    let c = analyze("cp b a");
    assert!(matches_deny("cp b a", &c));
    assert!(!matches_deny("cp a b", &c));
}

#[test]
fn analysis_shape() {
    let a = analyze("sudo -u root timeout 5 sed -i s/a/b/ /etc/x > /tmp/out");
    assert_eq!(a.commands.len(), 1);
    let c = &a.commands[0];
    assert_eq!(c.program, "sed");
    assert_eq!(c.args, vec!["-i", "s/a/b/", "/etc/x"]);
    assert_eq!(c.wrappers, vec!["sudo", "timeout"]);
    assert_eq!(c.writes_to, vec!["/tmp/out"]);
    assert!(c.tags.contains(&Privilege) && c.tags.contains(&Write));
    assert_eq!(c.rule.as_deref(), Some("sed -i"));
    assert!(!a.is_read_only());
    assert!(a.unknown_reason.is_none());

    let a = analyze("/bin/cat /etc/hostname");
    assert_eq!(a.commands[0].program, "/bin/cat");
    assert!(a.is_read_only());

    let a = analyze("find . -name '*.tmp' -exec rm {} \\;");
    assert_eq!(a.commands.len(), 2);
    assert_eq!(a.commands[0].program, "find");
    assert_eq!(a.commands[1].program, "rm");
    assert_eq!(a.commands[1].wrappers, vec!["find -exec"]);

    let a = analyze("bash -c 'ls /tmp'");
    assert_eq!(a.commands[0].wrappers, vec!["bash -c"]);

    let json = serde_json::to_string(&analyze("ls")).expect("serializes");
    assert!(json.contains("\"read\""));
}

#[test]
fn limits_and_garbage() {
    // too long
    let long = format!("echo {}", "a".repeat(MAX_COMMAND_CHARS));
    let a = analyze(&long);
    assert!(a.unknown_reason.as_deref().unwrap_or("").contains("longer"));
    assert!(a.commands.is_empty());
    // just under the limit still parses
    let ok = format!("echo {}", "a".repeat(MAX_COMMAND_CHARS - 10));
    assert!(analyze(&ok).is_read_only());
    // many commands
    let many = "ls;".repeat(3000);
    assert!(analyze(&many).is_read_only());
    // deep nesting must not overflow the stack
    for open in ["(", "$(", "`", "{ ", "((", "if x; then "] {
        let deep = open.repeat(2000);
        let a = analyze(&deep);
        assert!(a.unknown_reason.is_some(), "{open:?}");
    }
    let nested = format!("{}ls{}", "$(echo ".repeat(30), ")".repeat(30));
    assert!(analyze(&nested).unknown_reason.is_some());
    // brace bombs & integer-boundary brace ranges
    let bomb = "echo {a,b}{c,d}{e,f}{g,h}{i,j}{k,l}{m,n}{o,p}{q,r}{s,t}";
    assert!(analyze(bomb).tags.contains(&Read));
    let bomb = "rm {1..99999999}";
    assert!(analyze(bomb).tags.contains(&Destructive));
    for extreme in [
        "echo {1..2..-9223372036854775808}",
        "echo {-9223372036854775808..9223372036854775807}",
        "echo {9223372036854775800..9223372036854775807..10}",
        "echo {-9223372036854775800..-9223372036854775808..10}",
        "echo {a..z..9223372036854775807}",
    ] {
        assert!(analyze(extreme).tags.contains(&Read), "{extreme}");
    }
}

/// Deterministic noise: the analyzer must never panic and must stay consistent.
#[test]
fn fuzz_never_panics() {
    let pieces = [
        "ls", "rm", "-rf", "/", "|", "||", "&&", ";", "&", "(", ")", "{", "}", "$(", "`", "'",
        "\"", "\\", "<<", "<<-", "EOF", "\n", ">", ">>", "2>&1", "$", "${", "$((", "))", "=", "#",
        " ", "sudo", "sh -c", "if", "then", "fi", "for", "in", "do", "done", "case", "esac", ";;",
        "<(", "[[", "]]", "$'", "\\x41", "{a,b}", "*", "?", "xargs", "find", "-exec", "{}", "\\;",
        "bash", "-c", "eval", "é", "日本", "\t", "\r",
    ];
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..4000 {
        let len = (next() % 14) as usize + 1;
        let mut cmd = String::new();
        for _ in 0..len {
            cmd.push_str(pieces[(next() % pieces.len() as u64) as usize]);
        }
        let a = analyze(&cmd);
        if a.unknown_reason.is_some() {
            assert!(a.tags.contains(&Unknown), "{cmd:?}");
        }
        // anything that contains rm as a word and parses must be flagged
        if a.unknown_reason.is_none() && a.is_read_only() {
            assert!(
                a.commands
                    .iter()
                    .all(|c| !matches!(basename_of(&c.program), "rm")),
                "{cmd:?} was read-only but runs rm"
            );
        }
    }
}

fn basename_of(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}

#[test]
fn deny_star_stays_within_a_path_segment() {
    // The built-in `rm -rf /*` refuses the root and top-level directories...
    for cmd in ["rm -rf /*", "rm -rf /var", "sudo rm -rf /etc", "rm -rf //"] {
        assert!(
            matches_deny("rm -rf /*", &analyze(cmd)),
            "{cmd:?} should be denied"
        );
    }
    // ...but deeper paths are not hard-denied: the policy asks for them instead.
    for cmd in [
        "rm -rf /var/www/cache",
        "sudo bash -c 'rm -rf /var/www/cache'",
        "rm -rf /tmp/build/out",
    ] {
        assert!(
            !matches_deny("rm -rf /*", &analyze(cmd)),
            "{cmd:?} should not be denied"
        );
    }
    // `**` crosses directories: every device path, however deep.
    let dd = analyze("dd if=/dev/zero of=/dev/disk/by-id/nvme-x");
    assert!(matches_deny("dd of=/dev/**", &dd));
    assert!(!matches_deny("dd of=/dev/*", &dd));
    assert!(matches_deny(
        "dd of=/dev/**",
        &analyze("dd if=/dev/zero of=/dev/sda")
    ));
    // A lone `*` still matches any argument.
    assert!(matches_deny(
        "mkfs *",
        &analyze("mkfs.ext4 /dev/mapper/vg-data")
    ));
}

#[test]
fn input_redirections_are_recorded() {
    // `<`, `N<` and `<>` read a file; the policy needs it to judge deny paths.
    for cmd in [
        "cat < /etc/shadow",
        "cat 0</etc/shadow",
        "cat <>/etc/shadow",
    ] {
        let a = analyze(cmd);
        assert_eq!(a.commands[0].reads_from, vec!["/etc/shadow"], "{cmd:?}");
        assert_eq!(a.commands[0].program, "cat");
    }
    let a = analyze("cat <> /etc/shadow");
    assert_eq!(a.commands[0].writes_to, vec!["/etc/shadow"]);

    // A redirection on the group belongs to every command inside it.
    let a = analyze("{ cat; } < /etc/shadow");
    assert_eq!(a.commands[0].reads_from, vec!["/etc/shadow"]);

    // Built-in sinks and descriptors are not paths.
    for cmd in ["cat < /dev/null", "cat <&0", "cat <<EOF\nhi\nEOF"] {
        let a = analyze(cmd);
        assert!(
            a.commands.iter().all(|c| c.reads_from.is_empty()),
            "{cmd:?}"
        );
    }
    // Output redirections stay output-only.
    let a = analyze("cat > /tmp/x");
    assert!(a.commands[0].reads_from.is_empty());
    assert_eq!(a.commands[0].writes_to, vec!["/tmp/x"]);
}

#[test]
fn cd_tracking_resolves_relative_arguments() {
    // A literal absolute `cd` gives later relative arguments a directory.
    let a = analyze("cd /etc && cat shadow");
    assert!(a.is_read_only());
    assert_eq!(a.commands[1].program, "cat");
    assert_eq!(a.commands[1].cwd.as_deref(), Some("/etc"));

    let a = analyze("(cd /srv/app && cat log)");
    assert_eq!(a.commands[1].cwd.as_deref(), Some("/srv/app"));

    // A subshell's `cd` does not leak out of it; a brace group's does.
    let a = analyze("(cd /etc); cat shadow");
    assert_eq!(a.commands[1].cwd, None);
    let a = analyze("{ cd /etc; }; cat shadow");
    assert_eq!(a.commands[1].cwd.as_deref(), Some("/etc"));

    // The last literal `cd` wins.
    let a = analyze("cd /etc && cd /var && cat log");
    assert_eq!(a.commands[2].cwd.as_deref(), Some("/var"));

    // `-C dir` applies to the command that carries it.
    let a = analyze("tar -C /etc -cf - shadow");
    assert_eq!(a.commands[0].cwd.as_deref(), Some("/etc"));
    let a = analyze("git --directory=/srv/app status");
    assert_eq!(a.commands[0].cwd.as_deref(), Some("/srv/app"));
    // ...but not to the shell: the next command is back where it was.
    let a = analyze("tar -C /etc -cf - shadow; cat log");
    assert_eq!(a.commands[1].cwd, None);

    // A `cd` we can't follow leaves later relative paths unprovable.
    for cmd in [
        "cd $d && cat shadow",
        "cd .. && cat shadow",
        "cd - && cat shadow",
        "cd ~ && cat .ssh/id_rsa",
        "popd && cat shadow",
        "cd /etc && pushd && cat shadow",
        "cd $d && cat < shadow",
    ] {
        let a = analyze(cmd);
        assert!(
            a.unknown_reason.is_some(),
            "{cmd:?} should be unknown, got {a:?}"
        );
        assert!(!a.is_read_only(), "{cmd:?}");
    }
    // A command with no relative operand stays analyzable.
    assert!(analyze("cd $d && ls").is_read_only());
    // Absolute operands don't depend on the directory we lost track of.
    assert!(analyze("cd $d && cat /var/log/syslog").is_read_only());
}

/// The lexer's messages reach users through `unknown_reason`; `errors.rs` hints and callers
/// match on them.
#[test]
fn lexer_errors_keep_their_messages() {
    let nested = format!("echo {}x{}", "$(echo ".repeat(10), ")".repeat(10));
    let cases = [
        ("echo 'a", "unterminated single quote"),
        ("echo \"a", "unterminated double quote"),
        ("echo $(a", "unterminated $("),
        ("echo ${a", "unterminated ${"),
        ("echo `a", "unterminated backtick"),
        ("cat <(a", "unterminated process substitution"),
        ("echo $'a", "unterminated $'"),
        ("cat <<", "here-doc without delimiter"),
        ("cat <<\n", "here-doc without delimiter"),
        (nested.as_str(), "substitutions nested too deep"),
    ];
    for (cmd, msg) in cases {
        assert_eq!(
            analyze(cmd).unknown_reason.as_deref(),
            Some(format!("could not parse the command: {msg}").as_str()),
            "{cmd:?}"
        );
    }
}
