use super::*;
use bayesian_ssh::services::pqc::signature::{AUDIT_GENESIS_HASH, HybridSigningKeypair};

#[test]
fn parses_host_uris_for_pqc_scan() {
    assert_eq!(
        parse_host_for_pqc_scan("prod-db-01.internal", 22),
        Some(("prod-db-01.internal".into(), 22))
    );
    assert_eq!(
        parse_host_for_pqc_scan("ssh://admin@bastion.example.com:2222", 22),
        Some(("bastion.example.com".into(), 2222))
    );
    assert_eq!(
        parse_host_for_pqc_scan("ops@10.0.0.5", 2200),
        Some(("10.0.0.5".into(), 2200))
    );
    assert_eq!(
        parse_host_for_pqc_scan("ssh://[::1]:2222", 22),
        Some(("::1".into(), 2222))
    );
    assert_eq!(parse_host_for_pqc_scan("   ", 22), None);
}

#[test]
fn parses_klist_summary_active_and_missing() {
    let active = "Ticket cache: FILE:/tmp/krb5cc_1000\n\
                  Default principal: alice@CORP.EXAMPLE\n\n\
                  Valid starting     Expires            Service principal\n\
                  04/12/26 09:00:00  04/12/26 19:00:00  krbtgt/CORP.EXAMPLE@CORP.EXAMPLE\n";
    let (principal, valid, detail) = parse_klist_summary(active);
    assert_eq!(principal.as_deref(), Some("alice@CORP.EXAMPLE"));
    assert!(valid);
    assert!(detail.contains("alice@CORP.EXAMPLE"));

    let (p2, v2, _) = parse_klist_summary("klist: No credentials cache found");
    assert!(p2.is_none());
    assert!(!v2);
}

#[test]
fn aggregates_pqc_summary_counts_and_remediation_targets() {
    let items = vec![
        (
            "edge-01".into(),
            PqcBadge::PostQuantum {
                algorithm: "mlkem768x25519-sha256".into(),
            },
        ),
        (
            "legacy-01".into(),
            PqcBadge::Classical {
                algorithm: "curve25519-sha256".into(),
            },
        ),
        ("offline-01".into(), PqcBadge::Unknown),
        (
            "edge-02".into(),
            PqcBadge::PostQuantum {
                algorithm: "sntrup761x25519-sha512@openssh.com".into(),
            },
        ),
    ];
    let summary = aggregate_pqc_summary(&items);
    assert_eq!(summary.total_hosts, 4);
    assert_eq!(summary.pq_hosts, 2);
    assert_eq!(summary.classical_hosts, 1);
    assert!((summary.readiness_percent - 50.0).abs() < 0.01);
    assert_eq!(summary.remediation_targets, vec!["legacy-01".to_string()]);

    let empty = aggregate_pqc_summary(&[]);
    assert_eq!(empty.total_hosts, 0);
    assert_eq!(empty.readiness_percent, 0.0);
}

#[test]
fn pqc_hybrid_audit_chain_verification_detects_tampering() {
    let kp = HybridSigningKeypair::generate();
    let e0 = ChainedAuditEntry::sign_entry(&kp, 0, AUDIT_GENESIS_HASH, b"connect".to_vec());
    let e1 = ChainedAuditEntry::sign_entry(&kp, 1, e0.entry_hash, b"approve".to_vec());
    assert!(verify_pqc_chain(&[e0.clone(), e1.clone()], &kp.verifying_key()).is_ok());

    let mut tampered = e1;
    tampered.payload = b"tampered".to_vec();
    assert!(verify_pqc_chain(&[e0, tampered], &kp.verifying_key()).is_err());
}
