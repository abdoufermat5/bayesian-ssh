use bayesian_ssh::models::Connection;

use crate::app_core::connections::read_cast_preview_lines;
use crate::app_core::topology::build_topology_from_connections;
use crate::app_core::{AppCore, compute_pqc_summary, scan_ssh_pub_keys_in_dir};
use crate::topology::{NodeKind, TopologyNode};

#[test]
fn spotlight_filter_respects_query_and_pq_flag() {
    let core = AppCore::with_test_fixtures();
    let all = core.spotlight_filter("", false);
    assert!(all.len() >= 7);

    let pq = core.spotlight_filter("", true);
    assert!(pq.iter().all(|item| item.pqc.is_pq()));
    assert!(pq.len() < all.len());

    let pve = core.spotlight_filter("proxmox", false);
    assert!(!pve.is_empty());
    assert!(pve.iter().any(|item| item.name == "pve-lxc-104"));
}

#[test]
fn ai_proposal_and_tunnel_mutations_work() {
    let mut core = AppCore::with_test_fixtures();
    let prop_id = core.ai_proposals[0].id;
    core.approve_ai_proposal(prop_id, true);
    assert_eq!(core.ai_proposals[0].approved, Some(true));

    let tunnel_id = core.tunnels[0].id;
    let before = core.tunnels[0].active;
    core.toggle_tunnel(tunnel_id);
    assert_eq!(core.tunnels[0].active, !before);
}

#[test]
fn empty_fleet_reports_zero_pqc_and_local_only_topology() {
    let summary = compute_pqc_summary(&[]);
    assert_eq!(summary.total_hosts, 0);
    assert_eq!(summary.readiness_percent, 0.0);
    assert!(summary.remediation_targets.is_empty());

    let graph = build_topology_from_connections(&[], &[], None);
    assert_eq!(graph.nodes().len(), 1);
    assert_eq!(graph.nodes()[0].kind, NodeKind::LocalWorkstation);
    assert!(graph.edges().is_empty());
}

#[test]
fn topology_from_real_connections_links_bastions_and_hosts() {
    let direct = Connection::new("edge".into(), "edge.example".into(), "ops".into(), 22);
    let mut behind = Connection::new("db".into(), "10.0.0.5".into(), "pg".into(), 5432);
    behind.bastion = Some("jump.example".into());

    let graph = build_topology_from_connections(&[direct.clone(), behind.clone()], &[], None);
    assert_eq!(graph.nodes().len(), 4);
    assert_eq!(
        graph.route_chain_to(&direct.id.to_string()),
        vec!["local".to_string(), direct.id.to_string()]
    );
    assert_eq!(
        graph.route_chain_to(&behind.id.to_string()),
        vec![
            "local".to_string(),
            "bastion:jump.example".to_string(),
            behind.id.to_string(),
        ]
    );
}

#[test]
fn ssh_pub_key_scanner_ignores_private_keys() {
    let tmp = tempfile::tempdir().expect("tempdir");
    std::fs::write(tmp.path().join("id_ed25519"), b"PRIVATE KEY MATERIAL")
        .expect("write private key");
    std::fs::write(
        tmp.path().join("id_ed25519.pub"),
        b"ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAITest user@host\n",
    )
    .expect("write ed25519 pub");
    std::fs::write(
        tmp.path().join("id_rsa.pub"),
        b"ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAAB user@host\n",
    )
    .expect("write rsa pub");

    let keys = scan_ssh_pub_keys_in_dir(tmp.path());
    assert_eq!(
        keys,
        vec![
            ("id_ed25519.pub".to_string(), "ssh-ed25519".to_string()),
            ("id_rsa.pub".to_string(), "ssh-rsa".to_string()),
        ]
    );
}

#[test]
fn cast_preview_strips_ansi_and_caps_lines() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let cast_path = tmp.path().join("demo.cast");
    let content = concat!(
        "{\"version\":2,\"width\":80,\"height\":24}\n",
        "[0.1,\"o\",\"\\u001b[32mhello world\\u001b[0m\\r\\nsecond line\\r\\n\"]\n",
        "[0.2,\"i\",\"ignored input\\r\\n\"]\n",
    );
    std::fs::write(&cast_path, content).expect("write cast");

    let lines = read_cast_preview_lines(tmp.path().join("demo.cast").as_path(), 12);
    assert_eq!(lines, vec!["hello world", "second line"]);
}

#[test]
fn topology_represents_external_saved_multihop_and_default_bastions() {
    let saved_bastion = Connection::new("bastion-eu".into(), "10.0.0.1".into(), "ops".into(), 22);
    let mut api = Connection::new("api-01".into(), "10.0.1.10".into(), "ubuntu".into(), 22);
    api.bastion = Some("ops@10.0.0.1:22".into());

    let mut db = Connection::new("db-01".into(), "10.0.2.20".into(), "pg".into(), 22);
    db.bastion = Some("ops@jump1.corp:2222,jump2.corp".into());

    let graph = build_topology_from_connections(
        &[saved_bastion.clone(), api.clone(), db.clone()],
        &[],
        None,
    );
    let bastion_nodes: Vec<&TopologyNode> = graph
        .nodes()
        .iter()
        .filter(|n| n.kind == NodeKind::Bastion)
        .collect();
    assert_eq!(bastion_nodes.len(), 3);
    assert!(
        bastion_nodes
            .iter()
            .any(|n| n.id == saved_bastion.id.to_string())
    );
    assert!(bastion_nodes.iter().any(|n| n.id == "bastion:jump1.corp"));
    assert!(bastion_nodes.iter().any(|n| n.id == "bastion:jump2.corp"));

    assert_eq!(
        graph.route_chain_to(&api.id.to_string()),
        vec![
            "local".to_string(),
            saved_bastion.id.to_string(),
            api.id.to_string()
        ]
    );
    assert_eq!(
        graph.route_chain_to(&db.id.to_string()),
        vec![
            "local".to_string(),
            "bastion:jump1.corp".to_string(),
            "bastion:jump2.corp".to_string(),
            db.id.to_string(),
        ]
    );

    let worker = Connection::new("worker-01".into(), "10.0.3.30".into(), "root".into(), 22);
    let default_graph = build_topology_from_connections(
        std::slice::from_ref(&worker),
        &[],
        Some("ops@corp-jump.internal"),
    );
    assert_eq!(
        default_graph.route_chain_to(&worker.id.to_string()),
        vec![
            "local".to_string(),
            "bastion:corp-jump.internal".to_string(),
            worker.id.to_string(),
        ]
    );
}
