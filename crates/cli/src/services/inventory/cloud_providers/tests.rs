use super::*;
use serde_json::json;

#[test]
fn parse_terraform_k8s_azure_hetzner_do() {
    let tf = json!({
        "resources": [{
            "type": "aws_instance",
            "name": "web",
            "instances": [{
                "attributes": {
                    "id": "i-abc123",
                    "private_ip": "10.0.1.10",
                    "public_ip": "54.1.2.3",
                    "tags": { "Name": "web-prod", "env": "prod" }
                }
            }]
        }]
    });
    let tf_hosts = parse_terraform_state(&tf, "private", Some("ubuntu".into()));
    assert_eq!(tf_hosts.len(), 1);
    assert_eq!(tf_hosts[0].name, "web-prod");
    assert_eq!(tf_hosts[0].host, "10.0.1.10");
    assert_eq!(
        tf_hosts[0]
            .provider_meta
            .as_ref()
            .and_then(|m| m.provider.as_deref()),
        Some("terraform")
    );

    let k8s = json!({
        "items": [{
            "metadata": { "name": "node-1", "uid": "u-1", "labels": { "node-role.kubernetes.io/worker": "" } },
            "status": {
                "addresses": [{ "type": "InternalIP", "address": "10.240.0.5" }],
                "conditions": [{ "type": "Ready", "status": "True" }]
            }
        }]
    });
    let k8s_hosts = parse_k8s_nodes(&k8s, "internal", None, Some("prod-cluster"));
    assert_eq!(k8s_hosts.len(), 1);
    assert_eq!(k8s_hosts[0].host, "10.240.0.5");
    assert!(k8s_hosts[0].tags.contains(&"role:worker".to_string()));
    let k8s_meta = k8s_hosts[0].provider_meta.as_ref().expect("k8s meta");
    assert_eq!(k8s_meta.provider.as_deref(), Some("kubernetes"));
    assert_eq!(k8s_meta.cluster.as_deref(), Some("prod-cluster"));
    assert_eq!(k8s_meta.resource_kind.as_deref(), Some("node"));
    assert_eq!(k8s_meta.status.as_deref(), Some("ready"));

    let az = json!([{
        "id": "/sub/1/vm/db1",
        "name": "db-az-1",
        "powerState": "VM running",
        "privateIps": "10.1.0.4",
        "location": "westeurope",
        "resourceGroup": "rg-prod"
    }]);
    let az_hosts = parse_azure_vms(&az, "private", None, Some("sub-1"));
    assert_eq!(az_hosts.len(), 1);
    assert_eq!(az_hosts[0].name, "db-az-1");
    let az_meta = az_hosts[0].provider_meta.as_ref().expect("az meta");
    assert_eq!(az_meta.provider.as_deref(), Some("azure"));
    assert_eq!(az_meta.cluster.as_deref(), Some("sub-1"));
    assert_eq!(az_meta.node.as_deref(), Some("westeurope"));
    assert_eq!(az_meta.pool.as_deref(), Some("rg-prod"));

    let hz = json!({
        "servers": [{
            "id": 42,
            "name": "app-hz",
            "status": "running",
            "public_net": { "ipv4": { "ip": "95.216.1.2" } },
            "datacenter": { "name": "fsn1-dc14" },
            "server_type": { "cores": 4, "memory": 8.0 }
        }]
    });
    let hz_hosts = parse_hetzner_servers(&hz, "public", None);
    assert_eq!(hz_hosts.len(), 1);
    assert_eq!(hz_hosts[0].host, "95.216.1.2");
    let hz_meta = hz_hosts[0].provider_meta.as_ref().expect("hetzner meta");
    assert_eq!(hz_meta.provider.as_deref(), Some("hetzner"));
    assert_eq!(hz_meta.node.as_deref(), Some("fsn1-dc14"));
    assert_eq!(hz_meta.resource_kind.as_deref(), Some("server"));
    assert_eq!(hz_meta.status.as_deref(), Some("running"));
    assert_eq!(hz_meta.cpus, Some(4));
    assert_eq!(hz_meta.memory_mb, Some(8192));

    let do_json = json!({
        "droplets": [{
            "id": 99,
            "name": "worker-do",
            "status": "active",
            "vcpus": 2,
            "memory": 4096,
            "region": { "slug": "fra1" },
            "tags": ["prod"],
            "networks": { "v4": [{ "type": "public", "ip_address": "164.90.1.2" }] }
        }]
    });
    let do_hosts = parse_do_droplets(&do_json, "public", None);
    assert_eq!(do_hosts.len(), 1);
    assert_eq!(do_hosts[0].host, "164.90.1.2");
    let do_meta = do_hosts[0].provider_meta.as_ref().expect("do meta");
    assert_eq!(do_meta.provider.as_deref(), Some("digitalocean"));
    assert_eq!(do_meta.node.as_deref(), Some("fra1"));
    assert_eq!(do_meta.resource_kind.as_deref(), Some("droplet"));
    assert_eq!(do_meta.status.as_deref(), Some("active"));
    assert_eq!(do_meta.cpus, Some(2));
    assert_eq!(do_meta.memory_mb, Some(4096));
}

#[test]
fn parses_terraform_child_modules_recursively() {
    let tf_show = json!({
        "values": {
            "root_module": {
                "resources": [{
                    "type": "aws_instance",
                    "name": "root_web",
                    "values": {
                        "id": "i-root",
                        "private_ip": "10.0.0.1",
                        "tags": { "Name": "root-web" }
                    }
                }],
                "child_modules": [{
                    "address": "module.app",
                    "resources": [{
                        "type": "hcloud_server",
                        "name": "api",
                        "values": {
                            "id": "42",
                            "name": "child-api",
                            "ipv4_address": "95.216.10.20"
                        }
                    }],
                    "child_modules": [{
                        "address": "module.app.module.db",
                        "resources": [{
                            "type": "digitalocean_droplet",
                            "name": "pg",
                            "values": {
                                "id": "99",
                                "name": "grandchild-pg",
                                "ipv4_address_private": "10.10.0.5"
                            }
                        }]
                    }]
                }]
            }
        }
    });
    let hosts = parse_terraform_state(&tf_show, "private", None);
    assert_eq!(hosts.len(), 3);
    let names: Vec<&str> = hosts.iter().map(|h| h.name.as_str()).collect();
    assert_eq!(names, ["root-web", "child-api", "grandchild-pg"]);
}

#[test]
fn parses_k8s_running_pods_and_skips_non_running() {
    let pods = json!({
        "items": [
            {
                "metadata": {
                    "name": "web-7f9",
                    "namespace": "apps",
                    "uid": "pod-uid-1",
                    "labels": { "app": "web" }
                },
                "spec": { "nodeName": "node-a" },
                "status": { "phase": "Running" }
            },
            {
                "metadata": {
                    "name": "job-done",
                    "namespace": "batch",
                    "uid": "pod-uid-2"
                },
                "spec": { "nodeName": "node-b" },
                "status": { "phase": "Succeeded" }
            }
        ]
    });

    let hosts = parse_k8s_pods(&pods, Some("eks-prod"), Some("app".into()));
    assert_eq!(hosts.len(), 1);
    assert_eq!(hosts[0].external_id, "pod:pod-uid-1");
    assert_eq!(hosts[0].host, "k8s://eks-prod/apps/web-7f9");
    assert_eq!(
        hosts[0].console_uri.as_deref(),
        Some("k8s://eks-prod/apps/web-7f9")
    );
    assert!(hosts[0].tags.contains(&"ns:apps".to_string()));
    assert!(hosts[0].tags.contains(&"pod".to_string()));
    let meta = hosts[0].provider_meta.as_ref().expect("pod meta");
    assert_eq!(meta.provider.as_deref(), Some("kubernetes"));
    assert_eq!(meta.cluster.as_deref(), Some("eks-prod"));
    assert_eq!(meta.node.as_deref(), Some("node-a"));
    assert_eq!(meta.pool.as_deref(), Some("apps"));
    assert_eq!(meta.resource_kind.as_deref(), Some("pod"));
    assert_eq!(meta.status.as_deref(), Some("running"));
}
