use super::{AppConfig, HostKeyPolicy, TransportConfig, enforce_secure_dir, ensure_secure_dir};

#[test]
fn env_names_accept_ordinary_names() {
    for name in ["default", "prod", "staging-eu_1", "client.acme", "my env"] {
        assert!(AppConfig::validate_env_name(name).is_ok(), "{name}");
    }
}

#[test]
fn env_names_reject_path_traversal() {
    for name in [
        "", ".", "..", "../x", "a/b", "a\\b", "/etc", "C:", ".hidden", " x", "a\0b", "a\nb",
    ] {
        assert!(AppConfig::validate_env_name(name).is_err(), "{name:?}");
    }
    assert!(AppConfig::validate_env_name(&"a".repeat(65)).is_err());
}

#[test]
fn default_log_level_is_warn() {
    let cfg = AppConfig::default();
    assert_eq!(cfg.log_level, "warn");
    assert!(cfg.log_level_migrated);
}

#[test]
fn ai_trusted_tag_sources_default_empty_and_round_trip() {
    let mut cfg = AppConfig::default();
    assert!(cfg.ai.trusted_tag_sources.is_empty());

    cfg.ai.trusted_tag_sources = vec!["aws-prod".into(), "ansible".into()];
    let v = serde_json::to_value(&cfg).unwrap();
    assert_eq!(
        v["ai"]["trusted_tag_sources"],
        serde_json::json!(["aws-prod", "ansible"])
    );
    let back: AppConfig = serde_json::from_value(v).unwrap();
    assert_eq!(back.ai.trusted_tag_sources, cfg.ai.trusted_tag_sources);

    // A config written before the setting existed trusts no source's tags.
    let mut v = serde_json::to_value(AppConfig::default()).unwrap();
    v["ai"]
        .as_object_mut()
        .unwrap()
        .remove("trusted_tag_sources");
    let old: AppConfig = serde_json::from_value(v).unwrap();
    assert!(old.ai.trusted_tag_sources.is_empty());
}

#[test]
fn legacy_config_without_flag_is_not_marked_migrated() {
    let mut v = serde_json::to_value(AppConfig::default()).unwrap();
    v.as_object_mut().unwrap().remove("log_level_migrated");
    let cfg: AppConfig = serde_json::from_value(v).unwrap();
    assert!(!cfg.log_level_migrated);
}

#[test]
fn host_key_policy_parses_documented_values_and_ssh_aliases() {
    for (value, expected) in [
        ("strict", HostKeyPolicy::Strict),
        ("STRICT", HostKeyPolicy::Strict),
        ("Yes", HostKeyPolicy::Strict),
        ("accept-new", HostKeyPolicy::AcceptNew),
        ("Accept-New", HostKeyPolicy::AcceptNew),
        ("off", HostKeyPolicy::Off),
        ("NO", HostKeyPolicy::Off),
    ] {
        assert_eq!(HostKeyPolicy::parse(value), Some(expected), "{value}");
    }
    for value in ["", " accept-new", "accept_new", "ask", "maybe", "0"] {
        assert_eq!(HostKeyPolicy::parse(value), None, "{value:?}");
    }
}

#[test]
fn canonical_host_key_policy_values_round_trip() {
    for policy in [
        HostKeyPolicy::Strict,
        HostKeyPolicy::AcceptNew,
        HostKeyPolicy::Off,
    ] {
        assert_eq!(HostKeyPolicy::parse(policy.as_str()), Some(policy));
    }
}

#[test]
fn unknown_host_key_policy_fails_closed_to_strict() {
    assert_eq!(HostKeyPolicy::from_config("bogus"), HostKeyPolicy::Strict);
    // The *default* is accept-new; a typo must not become the default.
    assert_eq!(
        HostKeyPolicy::from_config(HostKeyPolicy::AcceptNew.as_str()),
        HostKeyPolicy::AcceptNew
    );
}

#[test]
fn unknown_policy_is_replaced_by_strict_on_load() {
    let mut transport = TransportConfig {
        force_subprocess: false,
        strict_host_key_checking: "strict-ish".into(),
    };
    assert_eq!(
        transport.sanitise_host_key_policy().as_deref(),
        Some("strict-ish")
    );
    assert_eq!(transport.strict_host_key_checking, "strict");
    assert_eq!(transport.host_key_policy(), HostKeyPolicy::Strict);
}

#[test]
fn recognised_aliases_are_kept_untouched() {
    let mut transport = TransportConfig {
        force_subprocess: false,
        strict_host_key_checking: "yes".into(),
    };
    assert_eq!(transport.sanitise_host_key_policy(), None);
    assert_eq!(transport.strict_host_key_checking, "yes");
    assert_eq!(transport.host_key_policy(), HostKeyPolicy::Strict);
}

#[cfg(unix)]
#[test]
fn ensure_secure_dir_creates_and_tightens_permissions() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let nested = tmp.path().join("a").join("b");

    // Creates missing directory with 0o700.
    ensure_secure_dir(&nested).unwrap();
    let mode = std::fs::symlink_metadata(&nested)
        .unwrap()
        .permissions()
        .mode()
        & 0o7777;
    assert_eq!(mode, 0o700);

    // Calling again on an already-0o700 directory succeeds via fast path.
    ensure_secure_dir(&nested).unwrap();
    let mode = std::fs::symlink_metadata(&nested)
        .unwrap()
        .permissions()
        .mode()
        & 0o7777;
    assert_eq!(mode, 0o700);

    // Widened permissions get tightened back to 0o700.
    std::fs::set_permissions(&nested, std::fs::Permissions::from_mode(0o755)).unwrap();
    ensure_secure_dir(&nested).unwrap();
    let mode = std::fs::symlink_metadata(&nested)
        .unwrap()
        .permissions()
        .mode()
        & 0o7777;
    assert_eq!(mode, 0o700);

    // `enforce_secure_dir` also tightens when needed and preserves 0o700.
    std::fs::set_permissions(&nested, std::fs::Permissions::from_mode(0o750)).unwrap();
    enforce_secure_dir(&nested);
    let mode = std::fs::symlink_metadata(&nested)
        .unwrap()
        .permissions()
        .mode()
        & 0o7777;
    assert_eq!(mode, 0o700);
}
