use super::c;
use crate::config::HostKeyPolicy;
use crate::services::transport::subprocess_impl::SubprocessTransport;
use crate::services::transport::subprocess_impl::argv::{
    ArgvExtras, HopOptions, jump_proxy_command, ssh_strict_host_key_value,
};
use std::path::PathBuf;

#[test]
fn argv_simple() {
    let argv = SubprocessTransport::build_exec_argv(&c(false, None, None), "uptime", "accept-new");
    assert_eq!(argv[0], "ssh");
    assert!(argv.contains(&"-p".to_string()));
    assert!(argv.contains(&"2222".to_string()));
    assert!(argv.contains(&"alice@target.example".to_string()));
    assert_eq!(argv.last().unwrap(), "uptime");
    // no -K, no -i, no -J
    assert!(!argv.contains(&"-K".to_string()));
    assert!(!argv.contains(&"-i".to_string()));
    assert!(!argv.contains(&"-J".to_string()));
}

#[test]
fn exec_argv_never_forces_tty() {
    for bastion in [None, Some("b.example")] {
        let argv =
            SubprocessTransport::build_exec_argv(&c(false, bastion, None), "uptime", "accept-new");
        assert!(argv.contains(&"-T".to_string()));
        assert!(!argv.contains(&"-t".to_string()));
        assert!(!argv.contains(&"-tt".to_string()));
        assert!(!argv.iter().any(|a| a.contains("RequestTTY=force")));
        assert!(!argv.iter().any(|a| a.contains(" -tt")));
    }
}

#[test]
fn argv_kerberos_adds_k_flag() {
    let argv = SubprocessTransport::build_exec_argv(&c(true, None, None), "uptime", "accept-new");
    assert!(argv.contains(&"-K".to_string()));
}

#[test]
fn argv_bastion_uses_proxy_command() {
    let argv = SubprocessTransport::build_exec_argv(
        &c(false, Some("b.example"), None),
        "uptime",
        "accept-new",
    );
    assert!(argv.iter().any(|a| a.contains("ProxyCommand=")));
    assert!(argv.iter().any(|a| a.contains("alice@b.example")));
}

#[test]
fn argv_kerberos_bastion_uses_proxy_command() {
    let argv = SubprocessTransport::build_exec_argv(
        &c(true, Some("b.example"), None),
        "ls -l /tmp",
        "accept-new",
    );
    assert!(argv.iter().any(|a| a.contains("ProxyCommand=")));
    assert!(argv.contains(&"-K".to_string()));
    assert!(argv.iter().any(|a| a.contains("alice@b.example")));
    assert!(argv.contains(&"ls -l /tmp".to_string()));
}

#[test]
fn argv_key_path_uses_i_flag() {
    let argv = SubprocessTransport::build_exec_argv(
        &c(false, None, Some("/k/id_ed25519")),
        "uptime",
        "accept-new",
    );
    assert!(argv.contains(&"-i".to_string()));
    assert!(argv.contains(&"/k/id_ed25519".to_string()));
}

#[test]
fn argv_shkc_threads_config_value() {
    let argv = SubprocessTransport::build_exec_argv(&c(false, None, None), "uptime", "strict");
    assert!(argv.iter().any(|a| a == "StrictHostKeyChecking=yes"));
    let argv_off = SubprocessTransport::build_exec_argv(&c(false, None, None), "uptime", "off");
    assert!(argv_off.iter().any(|a| a == "StrictHostKeyChecking=no"));
}

#[test]
fn ssh_shkc_value_accepts_ssh_aliases_and_fails_closed() {
    assert_eq!(ssh_strict_host_key_value("strict"), "yes");
    assert_eq!(ssh_strict_host_key_value("YES"), "yes");
    assert_eq!(ssh_strict_host_key_value("accept-new"), "accept-new");
    assert_eq!(ssh_strict_host_key_value("off"), "no");
    assert_eq!(ssh_strict_host_key_value("no"), "no");
    // A typo must not degrade to accept-new (which trusts an unknown host).
    assert_eq!(ssh_strict_host_key_value("accept_new"), "yes");
}

#[test]
fn shell_argv_simple() {
    let argv =
        SubprocessTransport::build_shell_argv(&c(false, None, None), HostKeyPolicy::AcceptNew);
    assert_eq!(argv[0], "ssh");
    assert!(argv.contains(&"-p".to_string()));
    assert!(argv.contains(&"2222".to_string()));
    assert!(argv.last().unwrap().contains("alice@target.example"));
}

#[test]
fn shell_argv_kerberos_adds_flags() {
    let argv =
        SubprocessTransport::build_shell_argv(&c(true, None, None), HostKeyPolicy::AcceptNew);
    assert!(argv.contains(&"-tt".to_string()));
    assert!(argv.contains(&"-K".to_string()));
    // Agent forwarding is a per-connection opt-in, not a Kerberos side effect.
    assert!(!argv.contains(&"-A".to_string()));
}

#[test]
fn shell_argv_forwards_the_agent_only_when_opted_in() {
    let mut conn = c(true, None, None);
    conn.forward_agent = true;
    let argv = SubprocessTransport::build_shell_argv(&conn, HostKeyPolicy::AcceptNew);
    let a = argv.iter().position(|x| x == "-A");
    let k = argv.iter().position(|x| x == "-K");
    assert!(a.is_some() && k.is_some() && a < Some(k.unwrap()));

    // Without Kerberos, -A alone still needs the opt-in.
    let plain =
        SubprocessTransport::build_shell_argv(&c(false, None, None), HostKeyPolicy::AcceptNew);
    assert!(!plain.contains(&"-A".to_string()));

    let mut keyed = c(false, None, None);
    keyed.forward_agent = true;
    let argv = SubprocessTransport::build_shell_argv(&keyed, HostKeyPolicy::AcceptNew);
    assert!(argv.contains(&"-A".to_string()));
    assert!(!argv.contains(&"-K".to_string()));
}

#[test]
fn exec_argv_never_forwards_the_agent() {
    for forward_agent in [false, true] {
        let mut conn = c(true, None, None);
        conn.forward_agent = forward_agent;
        let argv = SubprocessTransport::build_exec_argv(&conn, "uptime", "accept-new");
        assert!(!argv.contains(&"-A".to_string()), "{argv:?}");
        assert!(argv.contains(&"-K".to_string()));
    }
}

#[test]
fn interactive_bastion_uses_the_stored_port() {
    let plain = SubprocessTransport::build_shell_argv(
        &c(true, Some("b.example"), None),
        HostKeyPolicy::AcceptNew,
    );
    assert!(!plain.contains(&"-p".to_string()), "{plain:?}");
    assert!(plain.contains(&"alice@b.example".to_string()));

    let ported = SubprocessTransport::build_shell_argv(
        &c(true, Some("b.example:2222"), None),
        HostKeyPolicy::AcceptNew,
    );
    let p = ported.iter().position(|a| a == "-p").expect("-p present");
    assert_eq!(ported[p + 1], "2222");
    assert!(
        ported.contains(&"alice@b.example".to_string()),
        "{ported:?}"
    );
}

/// The bastion hop is the one bssh itself verifies, so it must follow the
/// configured policy instead of a hard-coded `accept-new`.
#[test]
fn shell_argv_bastion_hop_honours_the_configured_policy() {
    let conn = c(false, Some("b.example"), None);
    let expected = [
        (HostKeyPolicy::Strict, "StrictHostKeyChecking=yes"),
        (HostKeyPolicy::AcceptNew, "StrictHostKeyChecking=accept-new"),
        (HostKeyPolicy::Off, "StrictHostKeyChecking=no"),
    ];
    for (policy, option) in expected {
        let argv = SubprocessTransport::build_shell_argv(&conn, policy);
        let proxy = argv
            .iter()
            .find(|a| a.starts_with("ProxyCommand="))
            .expect("ProxyCommand present");
        assert!(proxy.contains(option), "{policy:?}: {proxy}");
        // The target prompt is still the user's ssh's (documented behaviour).
        assert!(
            !argv.iter().any(|a| a == option),
            "{policy:?} leaks to target"
        );
    }
}

#[test]
fn shell_argv_direct_connection_leaves_target_prompt_to_ssh() {
    // No bastion: nothing is enforced, OpenSSH's interactive `ask` applies.
    for policy in [
        HostKeyPolicy::Strict,
        HostKeyPolicy::AcceptNew,
        HostKeyPolicy::Off,
    ] {
        let argv = SubprocessTransport::build_shell_argv(&c(false, None, None), policy);
        assert!(
            !argv.iter().any(|a| a.starts_with("StrictHostKeyChecking=")),
            "{policy:?}: {argv:?}"
        );
    }
}

#[test]
fn destination_follows_double_dash() {
    let mut conn = c(false, None, None);
    conn.user = "-oProxyCommand=touch /tmp/pwned".into();
    let argv = SubprocessTransport::build_exec_argv(&conn, "uptime", "accept-new");
    let dd = argv.iter().position(|a| a == "--").expect("-- present");
    assert!(argv[dd + 1].starts_with("-oProxyCommand"));
    let shell = SubprocessTransport::build_shell_argv(&conn, HostKeyPolicy::AcceptNew);
    let dd = shell.iter().position(|a| a == "--").expect("-- present");
    assert_eq!(dd, shell.len() - 2);
}

#[test]
fn proxy_command_never_expands_unsafe_host() {
    let mut conn = c(false, Some("b.example"), None);
    conn.host = "x$(touch /tmp/pwned)".into();
    let argv = SubprocessTransport::build_exec_argv(&conn, "uptime", "accept-new");
    let proxy = argv
        .iter()
        .find(|a| a.starts_with("ProxyCommand="))
        .unwrap();
    assert!(!proxy.contains("%h"));
    assert!(proxy.contains("'x$(touch /tmp/pwned):2222'"));
    assert!(proxy.ends_with("-- alice@b.example"));

    // Shell-inert hosts keep `%h` so ~/.ssh/config HostName aliases work.
    let argv = SubprocessTransport::build_exec_argv(
        &c(false, Some("b.example"), None),
        "uptime",
        "accept-new",
    );
    let proxy = argv
        .iter()
        .find(|a| a.starts_with("ProxyCommand="))
        .unwrap();
    assert!(proxy.contains("-W %h:%p"));
}

#[test]
fn proxy_command_escapes_percent() {
    let mut conn = c(false, Some("b.example"), Some("/keys/100%key"));
    conn.bastion_user = Some("ops".into());
    let proxy = jump_proxy_command(&conn, "", "accept-new", &HopOptions::default());
    assert!(proxy.contains("-i /keys/100%%key"));
}

#[test]
fn hop_argv_is_batch_and_bounded_when_non_interactive() {
    let conn = c(false, Some("b.example"), Some("/keys/id_ed25519"));
    let hop = HopOptions {
        non_interactive: true,
        connect_timeout_secs: Some(9),
    };
    let proxy = jump_proxy_command(&conn, " -T", "accept-new", &hop);
    assert!(proxy.contains("-o BatchMode=yes"), "{proxy}");
    assert!(proxy.contains("-o ConnectTimeout=9"), "{proxy}");
    // The hop logs in as the connection's own user with its own key.
    assert!(proxy.contains("-i /keys/id_ed25519"), "{proxy}");
    assert!(proxy.ends_with("-- alice@b.example"), "{proxy}");

    // Interactive CLI hops keep prompting: no batch switches.
    let cli = jump_proxy_command(&conn, "", "accept-new", &HopOptions::default());
    assert!(!cli.contains("BatchMode"), "{cli}");
    assert!(!cli.contains("ConnectTimeout"), "{cli}");
}

#[test]
fn cert_hops_keep_the_original_bastion_identity() {
    // `exec.rs::agent_connection` swaps the target login to bssh-agent and keeps the
    // original bastion user (and the original key for the hop only).
    let mut conn = c(
        false,
        Some("b.example"),
        Some("/home/alice/.ssh/id_ed25519"),
    );
    conn.bastion_user = Some("ops".into());
    conn.user = "bssh-agent".into();
    let hop = HopOptions {
        non_interactive: true,
        connect_timeout_secs: Some(5),
    };
    let proxy = jump_proxy_command(&conn, " -T", "accept-new", &hop);
    assert!(proxy.ends_with("-- ops@b.example"), "{proxy}");

    // Without an explicit bastion user the raw helper falls back to `conn.user`;
    // exec.rs sets `bastion_user` before it calls this, which the exec test pins.
    conn.bastion_user = None;
    conn.user = "bssh-agent".into();
    let proxy = jump_proxy_command(&conn, " -T", "accept-new", &hop);
    assert!(proxy.ends_with("-- bssh-agent@b.example"), "{proxy}");
}

#[test]
fn cert_exec_argv_keeps_the_hop_key_and_offers_only_the_certificate() {
    let mut conn = c(
        false,
        Some("b.example"),
        Some("/home/alice/.ssh/id_ed25519"),
    );
    conn.bastion_user = Some("alice".into());
    let extras = ArgvExtras {
        cert: Some((PathBuf::from("/t/id"), PathBuf::from("/t/id-cert.pub"))),
        ..batch_extras()
    };
    let argv = SubprocessTransport::build_exec_argv_with(&conn, "id", "accept-new", &extras);
    let proxy = argv
        .iter()
        .find(|a| a.starts_with("ProxyCommand="))
        .expect("ProxyCommand");
    assert!(proxy.contains("-i /home/alice/.ssh/id_ed25519"), "{proxy}");
    assert!(proxy.contains("BatchMode=yes"), "{proxy}");
    assert!(proxy.ends_with("-- alice@b.example"), "{proxy}");
    // The target still authenticates with the certificate only.
    let target_keys: Vec<&String> = argv
        .iter()
        .enumerate()
        .filter(|(_, a)| *a == "-i")
        .map(|(i, _)| &argv[i + 1])
        .collect();
    assert_eq!(target_keys, vec!["/t/id"]);
}

pub(super) fn batch_extras() -> ArgvExtras {
    ArgvExtras {
        non_interactive: true,
        connect_timeout_secs: Some(7),
        cert: None,
        control_dir: None,
    }
}

#[test]
fn default_exec_argv_has_no_batch_options() {
    let argv = SubprocessTransport::build_exec_argv(&c(false, None, None), "uptime", "accept-new");
    assert!(!argv.iter().any(|a| a.starts_with("BatchMode")));
    assert!(!argv.iter().any(|a| a.starts_with("ConnectTimeout")));
    assert!(!argv.contains(&"-a".to_string()));
}

#[test]
fn batch_argv_never_prompts_and_never_forwards() {
    let argv = SubprocessTransport::build_exec_argv_with(
        &c(false, None, None),
        "uptime",
        "accept-new",
        &batch_extras(),
    );
    let has = |s: &str| argv.iter().any(|a| a == s);
    assert!(has("BatchMode=yes"));
    assert!(has("ConnectTimeout=7"));
    assert!(has("ClearAllForwardings=yes"));
    assert!(has("-a") && has("-x") && has("-T"));
    // The command is still the last word, after `--` and the destination.
    let n = argv.len();
    assert_eq!(argv[n - 1], "uptime");
    assert_eq!(argv[n - 2], "alice@target.example");
    assert_eq!(argv[n - 3], "--");
}

#[test]
fn cert_argv_offers_only_the_certificate() {
    let extras = ArgvExtras {
        cert: Some((PathBuf::from("/t/id"), PathBuf::from("/t/id-cert.pub"))),
        ..batch_extras()
    };
    // A per-connection key must not be offered next to the certificate.
    let argv = SubprocessTransport::build_exec_argv_with(
        &c(false, None, Some("/home/alice/.ssh/id_rsa")),
        "id",
        "accept-new",
        &extras,
    );
    assert!(argv.contains(&"IdentitiesOnly=yes".to_string()));
    assert!(argv.contains(&"CertificateFile=/t/id-cert.pub".to_string()));
    let keys: Vec<&String> = argv
        .iter()
        .enumerate()
        .filter(|(_, a)| *a == "-i")
        .map(|(i, _)| &argv[i + 1])
        .collect();
    assert_eq!(keys, vec!["/t/id"]);
}
