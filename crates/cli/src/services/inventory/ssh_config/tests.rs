use super::*;

#[test]
fn parses_case_insensitive_keywords_and_equals() {
    let cfg = "Host web\n  Hostname web.example.com\n  user=deploy\n  PORT = 2222\n  IdentityFile \"~/.ssh/my key\"\n";
    let hosts = parse_ssh_config(cfg);
    assert_eq!(
        hosts,
        vec![ParsedHost {
            alias: "web".into(),
            hostname: Some("web.example.com".into()),
            user: Some("deploy".into()),
            port: Some(2222),
            identity_file: Some("~/.ssh/my key".into()),
            ..Default::default()
        }]
    );
}

#[test]
fn match_block_does_not_leak_into_previous_host() {
    let cfg = "Host a\n  HostName a.example\nMatch host b\n  User root\n";
    let hosts = parse_ssh_config(cfg);
    assert_eq!(hosts.len(), 1);
    assert_eq!(hosts[0].user, None);
}

#[test]
fn multi_pattern_host_skips_wildcards_and_first_value_wins() {
    let cfg = "Host *\n  User global\nHost db1 db2 *.corp !bad\n  User one\n  User two\n";
    let hosts = parse_ssh_config(cfg);
    let names: Vec<_> = hosts.iter().map(|h| h.alias.as_str()).collect();
    assert_eq!(names, ["db1", "db2"]);
    assert!(hosts.iter().all(|h| h.user.as_deref() == Some("one")));
}

fn route(cfg: &str, alias: &str) -> ResolvedBastion {
    let hosts = parse_ssh_config(cfg);
    let host = hosts.iter().find(|h| h.alias == alias).unwrap();
    resolve_bastion(&hosts, host)
}

fn hop(bastion: &str, user: Option<&str>) -> BastionRoute {
    BastionRoute::Hop {
        bastion: bastion.into(),
        user: user.map(Into::into),
    }
}

#[test]
fn proxy_jump_to_alias_resolves_hostname_user_port() {
    let cfg = "Host bastion\n  HostName bastion.example.com\n  User deploy\n  Port 2200\n\
               Host db-prod\n  HostName db-prod\n  User deploy\n  ProxyJump bastion\n";
    let r = route(cfg, "db-prod");
    assert_eq!(r.route, hop("bastion.example.com:2200", Some("deploy")));
    assert!(r.warnings.is_empty());
    assert_eq!(route(cfg, "bastion").route, BastionRoute::Unset);
}

#[test]
fn proxy_jump_alias_without_hostname_uses_alias() {
    let cfg = "Host bastion\n  User deploy\nHost db\n  ProxyJump bastion\n";
    assert_eq!(route(cfg, "db").route, hop("bastion", Some("deploy")));
}

#[test]
fn proxy_jump_explicit_user_and_port() {
    let cfg = "Host db\n  ProxyJump ops@jump.example.com:2222\n";
    assert_eq!(
        route(cfg, "db").route,
        hop("jump.example.com:2222", Some("ops"))
    );
    let cfg = "Host db\n  ProxyJump jump.example.com:22\n";
    assert_eq!(route(cfg, "db").route, hop("jump.example.com", None));
}

#[test]
fn proxy_jump_explicit_overrides_alias_values() {
    let cfg = "Host b\n  HostName b.example\n  User x\n  Port 2200\n\
               Host db\n  ProxyJump y@b:2300\n";
    assert_eq!(route(cfg, "db").route, hop("b.example:2300", Some("y")));
}

#[test]
fn proxy_jump_ipv6_and_url_forms() {
    let cfg = "Host db\n  ProxyJump u@[fe80::1]:2222\n";
    assert_eq!(route(cfg, "db").route, hop("[fe80::1]:2222", Some("u")));
    let cfg = "Host db\n  ProxyJump ssh://u@jump:2201\n";
    assert_eq!(route(cfg, "db").route, hop("jump:2201", Some("u")));
}

#[test]
fn proxy_jump_chain_keeps_first_hop_and_warns() {
    let cfg = "Host db\n  ProxyJump a.example, u@b.example:2200\n";
    let r = route(cfg, "db");
    assert_eq!(r.route, hop("a.example", None));
    assert_eq!(r.warnings.len(), 1);
    assert!(r.warnings[0].contains("u@b.example:2200"));
    assert!(r.warnings[0].contains("a.example"));
}

#[test]
fn proxy_jump_none_is_direct() {
    let r = route("Host db\n  ProxyJump none\n", "db");
    assert_eq!(r.route, BastionRoute::Direct);
    assert!(r.warnings.is_empty());
}

#[test]
fn proxy_jump_wins_over_proxy_command_and_first_value_wins() {
    let cfg = "Host db\n  ProxyJump a\n  ProxyJump b\n  ProxyCommand ssh -W %h:%p c\n";
    assert_eq!(route(cfg, "db").route, hop("a", None));
}

#[test]
fn proxy_command_ssh_w_maps_to_bastion() {
    let cfg = "Host bastion\n  HostName b.example\n  User deploy\n\
               Host db\n  ProxyCommand ssh -W %h:%p bastion\n";
    assert_eq!(route(cfg, "db").route, hop("b.example", Some("deploy")));
    let cfg = "Host db\n  ProxyCommand ssh -q -W %h:%p ops@jump\n";
    assert_eq!(route(cfg, "db").route, hop("jump", Some("ops")));
}

#[test]
fn unsupported_proxy_command_warns_and_sets_nothing() {
    for cmd in [
        "nc -X 5 -x proxy:1080 %h %p",
        "ssh -o StrictHostKeyChecking=no -W %h:%p jump",
        "ssh -p 2222 -W %h:%p jump",
        "ssh jump nc %h %p",
        "ssh -W %h:%p",
    ] {
        let r = route(&format!("Host db\n  ProxyCommand {cmd}\n"), "db");
        assert_eq!(r.route, BastionRoute::Unset, "{cmd}");
        assert_eq!(r.warnings.len(), 1, "{cmd}");
        assert!(r.warnings[0].contains("not imported"));
    }
}

#[test]
fn no_proxy_means_unset() {
    let r = route("Host db\n  HostName db\n", "db");
    assert_eq!(r.route, BastionRoute::Unset);
    assert!(r.warnings.is_empty());
}

#[test]
fn wildcard_host_defaults_are_not_applied() {
    let cfg = "Host *\n  ProxyJump gw\nHost db\n  HostName db\n";
    assert_eq!(route(cfg, "db").route, BastionRoute::Unset);
}

#[test]
fn shared_host_block_applies_proxy_jump_to_every_alias() {
    let cfg = "Host a b\n  ProxyJump gw\n";
    assert_eq!(route(cfg, "a").route, hop("gw", None));
    assert_eq!(route(cfg, "b").route, hop("gw", None));
}

#[test]
fn follows_include_globs_and_guards_against_cycles() {
    let dir = tempfile::tempdir().expect("tempdir");
    let conf_d = dir.path().join("conf.d");
    std::fs::create_dir_all(&conf_d).expect("mkdir conf.d");

    let main_cfg = dir.path().join("config");
    let inc_a = conf_d.join("01-a.conf");
    let inc_b = conf_d.join("02-b.conf");
    let ignored = conf_d.join("notes.txt");

    std::fs::write(
        &main_cfg,
        "Include conf.d/*.conf\nHost main-host\n  HostName 10.0.0.1\n",
    )
    .unwrap();
    std::fs::write(
        &inc_a,
        format!(
            "Include {}\nHost alpha\n  HostName 10.0.0.2\n",
            main_cfg.display()
        ),
    )
    .unwrap();
    std::fs::write(&inc_b, "Host beta\n  HostName 10.0.0.3\n").unwrap();
    std::fs::write(&ignored, "Host should-not-load\n  HostName 10.0.0.9\n").unwrap();

    let hosts = load_ssh_config_with_includes(&main_cfg).expect("load with includes");
    let aliases: Vec<&str> = hosts.iter().map(|h| h.alias.as_str()).collect();
    assert_eq!(aliases, ["alpha", "beta", "main-host"]);
}
