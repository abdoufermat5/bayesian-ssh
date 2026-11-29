use super::{Case, analysis, call, cmd_call, host, operate, path_call};
use crate::services::ai::policy::ALL_HOSTS;
use crate::services::ai::types::{HostFacts, JailKind, Profile, RiskTag, Scope, ToolName};

pub(super) fn cases() -> Vec<Case> {
    use ToolName::*;
    let stg = host("web-1", &["staging"], JailKind::None);
    let other = host("db-9", &["lab"], JailKind::None);
    let ro = analysis("cat", &["/etc/hosts"], &[RiskTag::Read]);
    let wr = analysis(
        "systemctl",
        &["restart", "nginx"],
        &[RiskTag::ServiceChange],
    );

    vec![
        (
            "run asks",
            operate(),
            cmd_call(Run, "web-1", "systemctl restart nginx"),
            Some(wr.clone()),
            stg.clone(),
            'K',
            "write",
        ),
        (
            "run observe denied",
            {
                let mut p = operate();
                p.profile = Profile::Observe;
                p
            },
            cmd_call(Run, "web-1", "ls"),
            Some(ro.clone()),
            stg.clone(),
            'D',
            "profile.observe",
        ),
        (
            "edit_file observe denied",
            {
                let mut p = operate();
                p.profile = Profile::Observe;
                p
            },
            path_call(EditFile, "web-1", "/etc/nginx/a.conf"),
            None,
            stg.clone(),
            'D',
            "profile.observe",
        ),
        (
            "service observe denied",
            {
                let mut p = operate();
                p.profile = Profile::Observe;
                p
            },
            call(Service, Some("web-1")),
            None,
            stg.clone(),
            'D',
            "profile.observe",
        ),
        (
            "apply_change observe denied",
            {
                let mut p = operate();
                p.profile = Profile::Observe;
                p
            },
            call(ApplyChange, None),
            None,
            HostFacts::default(),
            'D',
            "profile.observe",
        ),
        (
            "propose_change operate asks",
            operate(),
            call(ProposeChange, None),
            None,
            HostFacts::default(),
            'K',
            "write",
        ),
        (
            "undo operate asks",
            operate(),
            call(Undo, None),
            None,
            HostFacts::default(),
            'K',
            "write",
        ),
        (
            "run deny pattern",
            operate(),
            cmd_call(Run, "web-1", "rm -rf /"),
            Some(analysis("rm", &["-rf", "/"], &[RiskTag::Destructive])),
            stg.clone(),
            'D',
            "deny",
        ),
        (
            "run deny pattern with trailing flag",
            operate(),
            cmd_call(Run, "web-1", "rm -rf / --no-preserve-root"),
            Some(analysis(
                "rm",
                &["-rf", "/", "--no-preserve-root"],
                &[RiskTag::Destructive],
            )),
            stg.clone(),
            'D',
            "deny",
        ),
        (
            "run deny pattern via full path",
            operate(),
            cmd_call(Run, "web-1", "/bin/mkfs /dev/sda"),
            Some(analysis(
                "/bin/mkfs",
                &["/dev/sda"],
                &[RiskTag::Destructive],
            )),
            stg.clone(),
            'D',
            "deny",
        ),
        (
            "run deny pattern raw text, no analysis",
            operate(),
            cmd_call(Run, "web-1", "ls; rm -rf /"),
            None,
            stg.clone(),
            'D',
            "deny",
        ),
        (
            "rm -rf on a deep path asks, rm -rf /* only covers the top level",
            operate(),
            cmd_call(Run, "web-1", "sudo bash -c 'rm -rf /var/www/cache'"),
            Some(analysis(
                "rm",
                &["-rf", "/var/www/cache"],
                &[RiskTag::Destructive, RiskTag::Privilege],
            )),
            stg.clone(),
            'K',
            "write",
        ),
        (
            "rm -rf on a top-level directory is denied",
            operate(),
            cmd_call(Run, "web-1", "rm -rf /var"),
            Some(analysis("rm", &["-rf", "/var"], &[RiskTag::Destructive])),
            stg.clone(),
            'D',
            "rm -rf /*",
        ),
        (
            "run deny glob dd",
            operate(),
            cmd_call(Run, "web-1", "dd of=/dev/sda if=x"),
            Some(analysis(
                "dd",
                &["of=/dev/sda", "if=x"],
                &[RiskTag::Destructive],
            )),
            stg.clone(),
            'D',
            "deny",
        ),
        (
            "run write to deny_path via redirect",
            operate(),
            cmd_call(Run, "web-1", "echo x > /etc/shadow"),
            Some({
                let mut a = analysis("echo", &["x"], &[RiskTag::Write]);
                a.commands[0].writes_to.push("/etc/shadow".into());
                a
            }),
            stg.clone(),
            'D',
            "deny_paths",
        ),
        (
            "run touching ssh dir denied",
            operate(),
            cmd_call(Run, "web-1", "cat /root/.ssh/authorized_keys"),
            Some(analysis(
                "cat",
                &["/root/.ssh/authorized_keys"],
                &[RiskTag::Read],
            )),
            stg.clone(),
            'D',
            "deny_paths",
        ),
        (
            "edit_file default tier",
            operate(),
            path_call(EditFile, "web-1", "/etc/nginx/a.conf"),
            None,
            stg.clone(),
            'K',
            "write",
        ),
        (
            "edit_file outside write_paths denied",
            {
                let mut p = operate();
                p.write_paths = vec!["/etc/nginx/**".into()];
                p
            },
            path_call(EditFile, "web-1", "/etc/passwd"),
            None,
            stg.clone(),
            'D',
            "write_paths",
        ),
        (
            "edit_file inside write_paths asks",
            {
                let mut p = operate();
                p.write_paths = vec!["/etc/nginx/**".into()];
                p
            },
            path_call(EditFile, "web-1", "/etc/nginx/conf.d/a.conf"),
            None,
            stg.clone(),
            'K',
            "write",
        ),
        (
            "edit_file dotdot out of write_paths denied",
            {
                let mut p = operate();
                p.write_paths = vec!["/etc/nginx/**".into()];
                p
            },
            path_call(EditFile, "web-1", "/etc/nginx/../passwd"),
            None,
            stg.clone(),
            'D',
            "write_paths",
        ),
        (
            "request_access asks even in observe",
            {
                let mut p = operate();
                p.profile = Profile::Observe;
                p
            },
            call(RequestAccess, None),
            None,
            HostFacts::default(),
            'K',
            "request_access",
        ),
        (
            "empty scope means no host",
            {
                let mut p = operate();
                p.scope = Scope::default();
                p
            },
            call(Observe, Some("web-1")),
            None,
            stg.clone(),
            'D',
            "scope",
        ),
        (
            "scope by host name",
            {
                let mut p = operate();
                p.scope = Scope {
                    tags: vec![],
                    hosts: vec!["web-*".into()],
                };
                p
            },
            call(Observe, Some("web-1")),
            None,
            stg.clone(),
            'A',
            "read",
        ),
        (
            "scope wildcard tag",
            {
                let mut p = operate();
                p.scope.tags = vec![ALL_HOSTS.into()];
                p
            },
            call(Observe, Some("db-9")),
            None,
            other.clone(),
            'A',
            "read",
        ),
    ]
}
