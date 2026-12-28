use super::argv::batch_extras;
use super::*;
use crate::config::HostKeyPolicy;
use crate::services::transport::subprocess_impl::{ShellExtras, SubprocessTransport};

#[test]
fn allow_password_exec_argv_uses_askpass_without_batch_mode() {
    let argv = SubprocessTransport::build_exec_argv_with_auth(
        &c(false, None, None),
        "uptime",
        "accept-new",
        &batch_extras(),
        true,
    );
    let has = |s: &str| argv.iter().any(|a| a == s);
    assert!(has("NumberOfPasswordPrompts=1"), "{argv:?}");
    assert!(!has("BatchMode=yes"), "{argv:?}");
    assert!(has("-T") && has("-a") && has("-x"), "{argv:?}");

    // A jump host also gets one askpass-able password try instead of BatchMode.
    let conn = c(false, Some("bastion.example"), None);
    let argv = SubprocessTransport::build_exec_argv_with_auth(
        &conn,
        "uptime",
        "accept-new",
        &batch_extras(),
        true,
    );
    let proxy = argv
        .iter()
        .find(|a| a.starts_with("ProxyCommand="))
        .expect("ProxyCommand");
    assert!(proxy.contains("NumberOfPasswordPrompts=1"), "{proxy}");
    assert!(!proxy.contains("BatchMode=yes"), "{proxy}");
}

#[test]
fn allow_password_shell_argv_uses_askpass_without_batch_mode() {
    let extras = ShellExtras {
        non_interactive: true,
        connect_timeout_secs: Some(9),
    };
    let conn = c(false, Some("bastion.example"), None);
    let argv = SubprocessTransport::build_shell_argv_ext_auth(
        &conn,
        HostKeyPolicy::AcceptNew,
        true,
        &extras,
        true,
    );
    let has = |s: &str| argv.iter().any(|a| a == s);
    assert!(has("NumberOfPasswordPrompts=1"), "{argv:?}");
    assert!(!has("BatchMode=yes"), "{argv:?}");
    let proxy = argv
        .iter()
        .find(|a| a.starts_with("ProxyCommand="))
        .expect("ProxyCommand");
    assert!(proxy.contains("NumberOfPasswordPrompts=1"), "{proxy}");
    assert!(!proxy.contains("BatchMode=yes"), "{proxy}");
}

#[test]
fn allow_password_forward_argv_caps_prompts_including_kerberos_hop() {
    let conn = c(false, None, None);
    let argv = SubprocessTransport::build_forward_argv(
        &conn,
        "127.0.0.1",
        8080,
        "db.internal",
        5432,
        "accept-new",
        true,
    );
    assert!(
        argv.iter().any(|a| a == "NumberOfPasswordPrompts=1"),
        "{argv:?}"
    );

    let dyn_argv =
        SubprocessTransport::build_dynamic_argv(&conn, "127.0.0.1", 1080, "accept-new", true);
    assert!(
        dyn_argv.iter().any(|a| a == "NumberOfPasswordPrompts=1"),
        "{dyn_argv:?}"
    );

    let remote = SubprocessTransport::build_remote_forward_argv(
        &conn,
        "127.0.0.1",
        8080,
        "127.0.0.1",
        3000,
        "accept-new",
        true,
    );
    assert!(
        remote.iter().any(|a| a == "NumberOfPasswordPrompts=1"),
        "{remote:?}"
    );

    let krb = c(true, Some("kjump.example"), None);
    let krb_argv = SubprocessTransport::build_forward_argv(
        &krb,
        "127.0.0.1",
        8080,
        "db.internal",
        5432,
        "accept-new",
        true,
    );
    let proxy = krb_argv
        .iter()
        .find(|a| a.starts_with("ProxyCommand="))
        .expect("ProxyCommand");
    assert!(proxy.contains("NumberOfPasswordPrompts=1"), "{proxy}");
}
