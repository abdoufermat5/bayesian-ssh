use super::*;
use crate::models::Source;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::fs;

fn make_source(name: &str, kind: SourceKind, config: Value) -> Source {
    Source::new(name.into(), kind, config)
}

fn no_env(_: &str) -> Option<String> {
    None
}

fn no_bins(_: &str) -> bool {
    false
}

#[test]
fn all_provider_form_specs_covers_thirteen_user_facing_kinds() {
    let specs = all_provider_form_specs();
    assert_eq!(specs.len(), 13);

    let mut seen = HashSet::new();
    for spec in &specs {
        assert_ne!(spec.kind, SourceKind::Team);
        assert!(
            seen.insert(spec.kind.as_str()),
            "duplicate spec for {}",
            spec.kind
        );
        assert!(!spec.display_name.is_empty());
        assert!(!spec.short_badge.is_empty());
        assert!(!spec.description.is_empty());
        assert!(!spec.fields.is_empty());

        let mut keys = HashSet::new();
        for field in &spec.fields {
            assert!(
                keys.insert(field.key.as_str()),
                "duplicate field key '{}' in {}",
                field.key,
                spec.kind
            );
        }
    }
}

#[test]
fn provider_form_spec_matches_key_metadata() {
    let pve = provider_form_spec(SourceKind::Proxmox);
    assert_eq!(pve.category, ProviderCategory::Hypervisor);
    assert!(pve.supports_tls);
    assert!(pve.supports_jump_via_hypervisor);
    assert!(pve.requires_cli.is_none());
    let token_secret = pve
        .fields
        .iter()
        .find(|f| f.key == "token_secret")
        .expect("token_secret field");
    assert!(token_secret.secret);
    assert_eq!(token_secret.auth_group.as_deref(), Some("token"));
    let include_stopped = pve
        .fields
        .iter()
        .find(|f| f.key == "include_stopped")
        .expect("include_stopped field");
    assert_eq!(include_stopped.default_value, "true");
    assert!(include_stopped.advanced);

    let vmware = provider_form_spec(SourceKind::Vmware);
    assert!(vmware.supports_tls);
    assert!(vmware.supports_jump_via_hypervisor);
    assert!(
        vmware
            .fields
            .iter()
            .any(|f| f.key == "include_powered_off" && f.default_value == "true")
    );

    let aws = provider_form_spec(SourceKind::Aws);
    assert_eq!(aws.requires_cli.as_deref(), Some("aws"));
    assert!(
        aws.fields
            .iter()
            .any(|f| f.key == "enable_ssm_console" && f.default_value == "true")
    );

    let ssh = provider_form_spec(SourceKind::SshConfig);
    assert!(
        ssh.fields
            .iter()
            .any(|f| f.key == "path" && f.default_value == "~/.ssh/config")
    );

    let team = provider_form_spec(SourceKind::Team);
    assert!(team.fields.is_empty());
}

#[test]
fn secret_fields_for_all_kinds() {
    assert_eq!(
        secret_fields_for(SourceKind::Proxmox),
        vec!["token_secret", "password"]
    );
    assert_eq!(secret_fields_for(SourceKind::Vmware), vec!["password"]);
    assert_eq!(secret_fields_for(SourceKind::Hetzner), vec!["api_token"]);
    assert_eq!(
        secret_fields_for(SourceKind::DigitalOcean),
        vec!["api_token"]
    );
    for kind in [
        SourceKind::Aws,
        SourceKind::Gcp,
        SourceKind::Azure,
        SourceKind::Kubernetes,
        SourceKind::Docker,
        SourceKind::Tailscale,
        SourceKind::SshConfig,
        SourceKind::Ansible,
        SourceKind::Terraform,
        SourceKind::Team,
    ] {
        assert!(
            secret_fields_for(kind).is_empty(),
            "expected no secret fields for {kind}"
        );
    }
}

#[test]
fn build_config_from_fields_aws_regions_bool_and_number() {
    let mut values = HashMap::new();
    values.insert(
        "regions".into(),
        " us-east-1, , eu-west-1 , ap-south-1 ".into(),
    );
    values.insert("profile".into(), "  prod  ".into());
    values.insert("address".into(), "public".into());
    values.insert("enable_ssm_console".into(), "false".into());
    values.insert("refresh_interval_secs".into(), "120".into());
    values.insert("bastion".into(), "   ".into());

    let cfg = build_config_from_fields(SourceKind::Aws, &values);
    assert_eq!(
        cfg,
        json!({
            "regions": ["us-east-1", "eu-west-1", "ap-south-1"],
            "profile": "prod",
            "address": "public",
            "enable_ssm_console": false,
            "refresh_interval_secs": 120
        })
    );
}

#[test]
fn build_config_from_fields_omits_empty_and_invalid_values() {
    let mut values = HashMap::new();
    values.insert("regions".into(), " , , ".into());
    values.insert("profile".into(), "".into());
    values.insert("enable_ssm_console".into(), "maybe".into());
    values.insert("refresh_interval_secs".into(), "abc".into());

    let cfg = build_config_from_fields(SourceKind::Aws, &values);
    assert_eq!(cfg, json!({}));
}

#[test]
fn build_config_from_fields_preserves_secret_and_parses_bool_variants() {
    let mut values = HashMap::new();
    values.insert("endpoint".into(), "https://pve.example:8006".into());
    values.insert("token_secret".into(), " s3cr3t! ".into());
    values.insert("password".into(), "   ".into());
    values.insert("include_stopped".into(), "yes".into());
    values.insert("jump_via_hypervisor".into(), "0".into());
    values.insert("refresh_interval_secs".into(), "0".into());

    let cfg = build_config_from_fields(SourceKind::Proxmox, &values);
    assert_eq!(
        cfg,
        json!({
            "endpoint": "https://pve.example:8006",
            "token_secret": " s3cr3t! ",
            "include_stopped": true,
            "jump_via_hypervisor": false,
            "refresh_interval_secs": 0
        })
    );
}

#[test]
fn discover_local_sources_in_is_hermetic_and_never_copies_secrets() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path();

    // ~/.ssh/config
    fs::create_dir_all(home.join(".ssh")).expect("mkdir .ssh");
    fs::write(
        home.join(".ssh/config"),
        "# comment\nHost web-1 web-2\n  HostName 10.0.0.1\nHost *.internal\n  User ops\nHost !bad\nHost web-1\nHost db\n",
    )
    .expect("write ssh config");

    // ~/.aws/config
    fs::create_dir_all(home.join(".aws")).expect("mkdir .aws");
    fs::write(
        home.join(".aws/config"),
        "[default]\nregion = us-east-1\n\n[profile prod]\nregion = eu-west-1\n",
    )
    .expect("write aws config");

    // ~/.config/gcloud
    let gcloud_dir = home.join(".config/gcloud/configurations");
    fs::create_dir_all(&gcloud_dir).expect("mkdir gcloud");
    fs::write(home.join(".config/gcloud/active_config"), "work\n").expect("write active_config");
    fs::write(
        gcloud_dir.join("config_work"),
        "[core]\naccount = dev@example.com\nproject = acme-prod\n",
    )
    .expect("write gcloud config");

    // ~/.azure/azureProfile.json with UTF-8 BOM
    fs::create_dir_all(home.join(".azure")).expect("mkdir .azure");
    fs::write(
        home.join(".azure/azureProfile.json"),
        "\u{feff}{\"subscriptions\":[{\"id\":\"sub-1\",\"name\":\"Dev\",\"isDefault\":false},{\"id\":\"sub-2\",\"name\":\"Prod\",\"isDefault\":true}]}",
    )
    .expect("write azure profile");

    // ~/.kube/config
    fs::create_dir_all(home.join(".kube")).expect("mkdir .kube");
    fs::write(
        home.join(".kube/config"),
        "apiVersion: v1\ncurrent-context: prod-cluster\ncontexts:\n- context:\n    cluster: prod\n  name: prod-cluster\n- context:\n    cluster: staging\n  name: staging\n",
    )
    .expect("write kubeconfig");

    // ~/.config/hcloud/cli.toml (contains a secret token that must NEVER be copied)
    fs::create_dir_all(home.join(".config/hcloud")).expect("mkdir hcloud");
    fs::write(
        home.join(".config/hcloud/cli.toml"),
        "active_context = \"main\"\n[[contexts]]\nname = \"main\"\ntoken = \"SUPER_SECRET_HCLOUD_TOKEN\"\n",
    )
    .expect("write hcloud");

    // ~/.config/doctl/config.yaml (contains a secret token that must NEVER be copied)
    fs::create_dir_all(home.join(".config/doctl")).expect("mkdir doctl");
    fs::write(
        home.join(".config/doctl/config.yaml"),
        "access-token: SUPER_SECRET_DO_TOKEN\n",
    )
    .expect("write doctl");

    let existing = vec![
        make_source("my-ssh", SourceKind::SshConfig, json!({})),
        make_source("aws-prod", SourceKind::Aws, json!({ "profile": "prod" })),
        make_source("ts", SourceKind::Tailscale, json!({})),
        make_source(
            "pve",
            SourceKind::Proxmox,
            json!({ "endpoint": "https://pve.local:8006/" }),
        ),
    ];

    let env = |key: &str| match key {
        "DOCKER_HOST" => Some("unix:///tmp/custom-docker.sock".into()),
        "PVE_ENDPOINT" => Some("https://pve.local:8006".into()),
        "PVE_TOKEN_ID" => Some("root@pam!bssh".into()),
        "PVE_TOKEN_SECRET" => Some("SHOULD_NOT_BE_READ".into()),
        "VSPHERE_ENDPOINT" => Some("https://vcenter.local".into()),
        "VSPHERE_PASSWORD" => Some("SHOULD_NOT_BE_READ".into()),
        _ => None,
    };

    let bins = |bin: &str| matches!(bin, "aws" | "tailscale" | "terraform" | "ansible-inventory");

    let found = discover_local_sources_in(Some(home), &existing, env, bins);

    let ssh = found
        .iter()
        .find(|d| d.kind == SourceKind::SshConfig)
        .expect("ssh-config detected");
    assert_eq!(ssh.summary, "~/.ssh/config (3 hosts)");
    assert!(ssh.already_configured);
    assert!(ssh.cli_available);

    let aws_default = found
        .iter()
        .find(|d| d.suggested_name == "aws")
        .expect("aws default detected");
    assert_eq!(aws_default.summary, "AWS profile 'default' (us-east-1)");
    assert!(!aws_default.already_configured);
    assert!(aws_default.cli_available);

    let aws_prod = found
        .iter()
        .find(|d| d.suggested_name == "aws-prod")
        .expect("aws prod detected");
    assert_eq!(
        aws_prod.config,
        json!({ "profile": "prod", "regions": ["eu-west-1"] })
    );
    assert!(aws_prod.already_configured);

    let gcp = found
        .iter()
        .find(|d| d.kind == SourceKind::Gcp)
        .expect("gcp detected");
    assert_eq!(gcp.summary, "GCP project 'acme-prod'");
    assert_eq!(gcp.config, json!({ "project": "acme-prod" }));
    assert!(!gcp.cli_available);

    let azure = found
        .iter()
        .find(|d| d.kind == SourceKind::Azure)
        .expect("azure detected");
    assert_eq!(azure.summary, "Azure subscription 'Prod'");
    assert_eq!(azure.config, json!({ "subscription": "sub-2" }));

    let k8s = found
        .iter()
        .find(|d| d.kind == SourceKind::Kubernetes)
        .expect("k8s detected");
    assert_eq!(
        k8s.summary,
        "Kubernetes context 'prod-cluster' (2 contexts)"
    );
    assert_eq!(
        k8s.config,
        json!({ "profile": "prod-cluster", "mode": "nodes" })
    );

    let hetzner = found
        .iter()
        .find(|d| d.kind == SourceKind::Hetzner)
        .expect("hetzner detected");
    assert_eq!(hetzner.summary, "Hetzner CLI context 'main'");
    assert_eq!(hetzner.config, json!({}));

    let do_src = found
        .iter()
        .find(|d| d.kind == SourceKind::DigitalOcean)
        .expect("digitalocean detected");
    assert_eq!(do_src.config, json!({}));

    let docker = found
        .iter()
        .find(|d| d.kind == SourceKind::Docker)
        .expect("docker detected");
    assert_eq!(
        docker.config,
        json!({ "socket": "unix:///tmp/custom-docker.sock" })
    );

    let pve = found
        .iter()
        .find(|d| d.kind == SourceKind::Proxmox)
        .expect("proxmox detected");
    assert_eq!(
        pve.config,
        json!({
            "endpoint": "https://pve.local:8006",
            "auth_mode": "token",
            "token_id": "root@pam!bssh",
            "token_secret": "env:PVE_TOKEN_SECRET"
        })
    );
    assert!(pve.already_configured);

    let vmware = found
        .iter()
        .find(|d| d.kind == SourceKind::Vmware)
        .expect("vmware detected");
    assert_eq!(
        vmware.config,
        json!({
            "endpoint": "https://vcenter.local",
            "password": "env:VSPHERE_PASSWORD"
        })
    );
    assert!(!vmware.already_configured);

    let ts = found
        .iter()
        .find(|d| d.kind == SourceKind::Tailscale)
        .expect("tailscale detected");
    assert!(ts.already_configured);
    assert!(ts.cli_available);

    assert!(found.iter().any(|d| d.kind == SourceKind::Ansible));
    assert!(found.iter().any(|d| d.kind == SourceKind::Terraform));

    // Global secret leak guard across all serialized outputs.
    let serialized = serde_json::to_string(&found).expect("serialize detected");
    assert!(!serialized.contains("SUPER_SECRET_HCLOUD_TOKEN"));
    assert!(!serialized.contains("SUPER_SECRET_DO_TOKEN"));
    assert!(!serialized.contains("SHOULD_NOT_BE_READ"));
}

#[test]
fn discover_podman_socket_via_xdg_runtime_dir() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let podman_dir = tmp.path().join("podman");
    fs::create_dir_all(&podman_dir).expect("mkdir podman");
    let sock_path = podman_dir.join("podman.sock");
    fs::write(&sock_path, "").expect("touch podman.sock");

    let xdg = tmp.path().display().to_string();
    let found = discover_local_sources_in(
        None,
        &[],
        |key| (key == "XDG_RUNTIME_DIR").then(|| xdg.clone()),
        no_bins,
    );

    let podman = found
        .iter()
        .find(|d| d.suggested_name == "podman")
        .expect("podman detected");
    assert_eq!(podman.summary, "Local Podman socket");
    assert_eq!(
        podman.config,
        json!({ "socket": sock_path.display().to_string() })
    );
    assert!(!podman.already_configured);

    let existing = vec![make_source("local-docker", SourceKind::Docker, json!({}))];
    let found_after = discover_local_sources_in(
        None,
        &existing,
        |key| (key == "XDG_RUNTIME_DIR").then(|| xdg.clone()),
        no_bins,
    );
    let podman_after = found_after
        .iter()
        .find(|d| d.suggested_name == "podman")
        .expect("podman still detected");
    assert!(podman_after.already_configured);
}

#[test]
fn discover_cli_fallback_when_no_files_exist() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let found = discover_local_sources_in(Some(tmp.path()), &[], no_env, |bin| {
        matches!(
            bin,
            "aws" | "gcloud" | "az" | "kubectl" | "hcloud" | "doctl"
        )
    });

    for kind in [
        SourceKind::Aws,
        SourceKind::Gcp,
        SourceKind::Azure,
        SourceKind::Kubernetes,
        SourceKind::Hetzner,
        SourceKind::DigitalOcean,
    ] {
        let entry = found
            .iter()
            .find(|d| d.kind == kind)
            .unwrap_or_else(|| panic!("expected CLI fallback for {kind}"));
        assert!(entry.cli_available);
        assert!(!entry.already_configured);
    }
}
