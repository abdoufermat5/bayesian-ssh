use super::*;
use bayesian_ssh::services::security::AuditFindingDto;

#[test]
fn validates_ssh_key_filenames() {
    assert_eq!(
        validate_ssh_key_name("id_ed25519").as_deref(),
        Ok("id_ed25519")
    );
    assert_eq!(
        validate_ssh_key_name("  prod-bastion_2026.key ").as_deref(),
        Ok("prod-bastion_2026.key")
    );
    for bad in [
        "", "   ", ".", "..", "../evil", "dir/key", "dir\\key", "a..b", ".hidden", "-flag",
        "bad key", "key;rm",
    ] {
        assert!(
            validate_ssh_key_name(bad).is_err(),
            "expected '{bad}' to be rejected"
        );
    }
    assert!(validate_ssh_key_name(&"a".repeat(MAX_KEY_NAME_LEN + 1)).is_err());
}

#[test]
fn maps_audit_report_dto_to_snapshot() {
    let dto = AuditReportDto {
        score: 63,
        grade: "C".into(),
        rating: "NEEDS IMPROVEMENT".into(),
        findings: vec![
            AuditFindingDto {
                severity: "critical".into(),
                title: "HostKey Off".into(),
                description: "Off.".into(),
                remediation: "Enable.".into(),
            },
            AuditFindingDto {
                severity: "warning".into(),
                title: "Loose Key".into(),
                description: "0644.".into(),
                remediation: "chmod 600.".into(),
            },
            AuditFindingDto {
                severity: "info".into(),
                title: "Stale Host".into(),
                description: ">90d.".into(),
                remediation: "Prune.".into(),
            },
        ],
        total_critical: 1,
        total_warning: 1,
        total_info: 1,
    };
    let snap = map_audit_report(dto, "12:34:56 UTC".into());
    assert!(snap.ran);
    assert_eq!(
        (snap.score, snap.grade.as_str(), snap.rating.as_str()),
        (63, "C", "NEEDS IMPROVEMENT")
    );
    assert_eq!((snap.critical, snap.warning, snap.info), (1, 1, 1));
    assert_eq!(snap.findings.len(), 3);
    assert_eq!(snap.findings[0].severity, "critical");
    assert_eq!(snap.last_run_at.as_deref(), Some("12:34:56 UTC"));
}

#[test]
fn fixes_insecure_private_key_permissions_in_temp_dir() {
    let dir = tempfile::tempdir().expect("tempdir");
    let loose = dir.path().join("id_loose");
    let tight = dir.path().join("id_tight");
    std::fs::write(dir.path().join("id_loose.pub"), "ssh-ed25519 AAAA t\n").expect("pub");
    std::fs::write(&loose, "mock-private-key").expect("priv");
    std::fs::write(dir.path().join("id_tight.pub"), "ssh-ed25519 AAAA t\n").expect("pub");
    std::fs::write(&tight, "mock-private-key").expect("priv");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&loose, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        std::fs::set_permissions(&tight, std::fs::Permissions::from_mode(0o600)).expect("chmod");
    }

    let (fixed, errors) = fix_private_key_permissions_in_dir(dir.path());
    assert!(errors.is_empty(), "unexpected errors: {errors:?}");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fixed, 1);
        assert_eq!(
            std::fs::metadata(&loose).expect("m").permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(&tight).expect("m").permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            fix_private_key_permissions_in_dir(dir.path()),
            (0, Vec::new())
        );
    }
    #[cfg(not(unix))]
    {
        assert_eq!(fixed, 0);
    }
}
