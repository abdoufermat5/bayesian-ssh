use super::*;
use crate::services::ai::types::Enforcement;

fn host(name: &str) -> HostReport {
    HostReport {
        host: name.into(),
        reachable: true,
        agent_user: true,
        agent_groups: vec!["bssh-agent".into(), "adm".into()],
        agent_home: Some("/var/lib/bssh-agent".into()),
        jail: JailKind::Bubblewrap,
        ca_trusted: Some(false),
        principals_mapped: Some(false),
        enforcement: Enforcement {
            jail: JailKind::Bubblewrap,
            certificates: false,
            agent_user: true,
        },
        ..HostReport::default()
    }
}

fn report(hosts: Vec<HostReport>) -> DoctorReport {
    let routes = hosts
        .iter()
        .map(|h| {
            (
                h.host.clone(),
                RouteReport {
                    route: "direct".into(),
                    notes: Vec::new(),
                    kerberos_bastion: false,
                },
            )
        })
        .collect();
    DoctorReport {
        local: LocalReport {
            ca_initialised: true,
            ca_fingerprint: Some("SHA256:abc".into()),
            ca_sealed: false,
        },
        warnings: Vec::new(),
        routes,
        hosts,
        sudoers: vec![SudoersSuggestion {
            line: "bssh-agent ALL=(root) NOPASSWD: /usr/bin/systemctl reload nginx".into(),
            why: "nginx".into(),
        }],
        egress_note: hostsetup::EGRESS_NOTE,
    }
}

/// A connection with a Kerberos bastion and no ticket, as OVH "The Bastion" users have.
fn bastioned(name: &str) -> Connection {
    let mut c = Connection {
        bastion: Some("bastion".into()),
        use_kerberos: true,
        ..Connection::new(name.into(), "10.0.0.9".into(), "deploy".into(), 22)
    };
    c.tags = vec!["prod".into()];
    c
}

#[test]
fn route_names_each_hop_and_kerberos_bastion_limits() {
    let r = route_report(&bastioned("web-1"), None, Some(false));
    assert_eq!(r.route, "Kerberos bastion bastion");
    assert!(
        r.notes
            .iter()
            .any(|n| n.contains("commands run as your user through the bastion")),
        "{r:?}"
    );
    assert!(
        r.notes
            .iter()
            .any(|n| n.contains("certificates") && n.contains("file reads and edits")),
        "{r:?}"
    );
    assert!(r.notes.iter().any(|n| n.contains("run `kinit`")), "{r:?}");

    // A ticket that exists is reported as fine, without advice.
    let ok = route_report(&bastioned("web-1"), None, Some(true));
    assert!(
        ok.notes
            .iter()
            .any(|n| n.contains("Kerberos ticket: valid"))
    );
    assert!(!ok.notes.iter().any(|n| n.contains("kinit")));

    // A plain jump host and a Kerberos connection with no ticket.
    let mut jump = bastioned("web-2");
    jump.use_kerberos = false;
    let j = route_report(&jump, None, Some(false));
    assert_eq!(j.route, "jump host bastion");
    assert!(j.notes.is_empty(), "{j:?}");

    let direct = Connection::new("db-1".into(), "10.0.0.10".into(), "deploy".into(), 22);
    assert_eq!(route_report(&direct, None, None).route, "direct");

    // `~/.ssh/config` ProxyJump is named when bssh stores no bastion itself.
    let cfg = crate::services::inventory::ssh_config::parse_ssh_config(
        "Host db-1\n  HostName 10.0.0.10\n  ProxyJump ops@jump-1\n",
    );
    assert_eq!(
        route_report(&direct, Some(&cfg), None).route,
        "ssh_config ProxyJump jump-1"
    );
}

#[test]
fn untrusted_source_tags_are_a_warning_not_silence() {
    let mut config = AppConfig::default_for_env("test");
    let mut conn = bastioned("web-1");
    conn.source_id = Some(uuid::Uuid::new_v4());
    conn.tags = vec!["prod".into()];
    let sources: std::collections::HashMap<_, _> =
        [(conn.source_id.unwrap(), "team-vault".to_string())]
            .into_iter()
            .collect();
    let w = policy_warnings(&config, "default", std::slice::from_ref(&conn), &sources);
    assert!(
        w.iter()
            .any(|m| m.contains("team-vault") && m.contains("trusted_tag_sources")),
        "{w:?}"
    );
    // Once the source is trusted, the warning goes away.
    config.ai.trusted_tag_sources = vec!["team-vault".into()];
    let w = policy_warnings(&config, "default", std::slice::from_ref(&conn), &sources);
    assert!(!w.iter().any(|m| m.contains("team-vault")), "{w:?}");
}

#[test]
fn text_report_names_each_problem_and_the_fix() {
    let mut down = host("db-1");
    down.reachable = false;
    down.error = Some("connection refused".into());
    let mut bare = host("web-2");
    bare.agent_user = false;
    bare.jail = JailKind::None;
    bare.ca_trusted = None;
    let text = render_text(&report(vec![host("web-1"), bare, down]), None);
    assert!(text.contains("web-1  [jail-enforced]"), "{text}");
    assert!(text.contains("ok    jail: bubblewrap"));
    assert!(text.contains(
        "warn  CA not trusted (writes are client-enforced): run `bssh ai ca trust web-1`"
    ));
    assert!(text.contains("FAIL  no user bssh-agent: run `bssh ai setup web-2`"));
    assert!(text.contains("no read-only jail"));
    assert!(text.contains("skip  CA trust"));
    assert!(text.contains("FAIL  unreachable: connection refused"));
    assert!(text.contains("bssh-agent ALL=(root) NOPASSWD: /usr/bin/systemctl reload nginx"));
    assert!(text.contains("Egress:"));
    assert!(text.contains("CA SHA256:abc (0600 file)"));
}

#[test]
fn json_report_carries_the_same_facts() {
    let v = serde_json::to_value(report(vec![host("web-1")])).unwrap();
    assert_eq!(v["hosts"][0]["host"], "web-1");
    assert_eq!(v["hosts"][0]["jail"], "bubblewrap");
    assert_eq!(v["hosts"][0]["ca_trusted"], false);
    assert_eq!(v["local"]["ca_fingerprint"], "SHA256:abc");
    assert!(
        v["sudoers"][0]["line"]
            .as_str()
            .unwrap()
            .starts_with("bssh-agent ALL=(root)")
    );
    assert!(v["egress_note"].as_str().unwrap().contains("firewall"));
}
