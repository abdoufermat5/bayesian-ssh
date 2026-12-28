use super::c;
use crate::services::transport::subprocess_impl::SubprocessTransport;

#[test]
fn remote_forward_argv_direct_includes_exit_on_forward_failure_and_spec() {
    let argv = SubprocessTransport::build_remote_forward_argv(
        &c(false, None, Some("/k/id_ed25519")),
        "127.0.0.1",
        9090,
        "127.0.0.1",
        3000,
        "strict",
        false,
    );
    assert_eq!(argv[0], "ssh");
    assert!(argv.contains(&"-N".to_string()));
    assert!(argv.contains(&"ExitOnForwardFailure=yes".to_string()));
    assert!(argv.contains(&"StrictHostKeyChecking=yes".to_string()));
    assert!(argv.contains(&"-i".to_string()));
    assert!(argv.contains(&"/k/id_ed25519".to_string()));
    let r = argv.iter().position(|a| a == "-R").expect("-R present");
    assert_eq!(argv[r + 1], "127.0.0.1:9090:127.0.0.1:3000");
    let dd = argv.iter().position(|a| a == "--").expect("-- present");
    assert_eq!(argv[dd + 1], "alice@target.example");
}

#[test]
fn remote_forward_argv_omits_empty_bind_and_brackets_ipv6() {
    let empty_bind = SubprocessTransport::build_remote_forward_argv(
        &c(false, None, None),
        "",
        9090,
        "localhost",
        3000,
        "accept-new",
        false,
    );
    let r = empty_bind.iter().position(|a| a == "-R").unwrap();
    assert_eq!(empty_bind[r + 1], "9090:localhost:3000");

    let ipv6 = SubprocessTransport::build_remote_forward_argv(
        &c(false, None, None),
        "::1",
        9090,
        "::1",
        3000,
        "accept-new",
        false,
    );
    let r = ipv6.iter().position(|a| a == "-R").unwrap();
    assert_eq!(ipv6[r + 1], "[::1]:9090:[::1]:3000");
}

#[test]
fn remote_forward_argv_routes_jump_kerberos_and_cloud_proxy_command() {
    // Classic ProxyJump bastion
    let mut jump = c(false, Some("bastion.example:2222"), None);
    jump.bastion_user = Some("ops".into());
    let jump_argv = SubprocessTransport::build_remote_forward_argv(
        &jump,
        "0.0.0.0",
        8080,
        "127.0.0.1",
        8000,
        "accept-new",
        false,
    );
    let j = jump_argv
        .iter()
        .position(|a| a == "-J")
        .expect("-J present");
    assert_eq!(jump_argv[j + 1], "ops@bastion.example:2222");

    // Kerberos bastion propagates -K onto the ProxyCommand hop
    let krb = c(true, Some("kjump.example"), None);
    let krb_argv = SubprocessTransport::build_remote_forward_argv(
        &krb,
        "127.0.0.1",
        8080,
        "127.0.0.1",
        8000,
        "accept-new",
        false,
    );
    assert!(krb_argv.contains(&"-K".to_string()));
    let proxy = krb_argv
        .iter()
        .find(|a| a.starts_with("ProxyCommand="))
        .expect("ProxyCommand for kerberos bastion");
    assert!(proxy.contains("ssh -K -T"), "{proxy}");
    assert!(proxy.ends_with("-- alice@kjump.example"), "{proxy}");

    // Cloud transports (SSM, IAP, Cloudflare, Azure Bastion) emit ProxyCommand, never -J
    for uri in [
        "ssm://us-east-1",
        "iap://my-proj/us-central1-a",
        "cloudflared://",
        "az-bastion://rg-prod/bastion-1",
    ] {
        let cloud_conn = c(false, Some(uri), None);
        let argv = SubprocessTransport::build_remote_forward_argv(
            &cloud_conn,
            "127.0.0.1",
            9000,
            "127.0.0.1",
            3000,
            "accept-new",
            false,
        );
        assert!(!argv.contains(&"-J".to_string()), "{uri}: {argv:?}");
        assert!(
            argv.iter().any(|a| a.starts_with("ProxyCommand=")),
            "{uri}: {argv:?}"
        );
    }
}
