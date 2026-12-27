use super::{InventoryProvider, config_str, run_command};
use crate::models::{DiscoveredHost, ProviderMeta, Source};
use anyhow::{Context, Result, anyhow};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};

pub struct AnsibleProvider;

impl InventoryProvider for AnsibleProvider {
    fn fetch(&self, source: &Source) -> Result<Vec<DiscoveredHost>> {
        let inventory = config_str(&source.config, "inventory").ok_or_else(|| {
            anyhow!(
                "ansible source '{}' has no inventory file configured",
                source.name
            )
        })?;

        let output = run_command(
            "ansible-inventory",
            &["-i".to_string(), inventory, "--list".to_string()],
            "install ansible",
        )?;
        let value: Value =
            serde_json::from_str(&output).context("ansible-inventory returned invalid JSON")?;
        Ok(parse_inventory(&value))
    }
}

/// Turn `ansible-inventory --list` output into hosts. Group names become tags,
/// following `children` so a host inherits the tags of its parent groups.
fn parse_inventory(root: &Value) -> Vec<DiscoveredHost> {
    let hostvars = root
        .get("_meta")
        .and_then(|meta| meta.get("hostvars"))
        .and_then(|vars| vars.as_object());

    let groups: HashMap<&str, &Map<String, Value>> = root
        .as_object()
        .map(|object| {
            object
                .iter()
                .filter_map(|(name, value)| {
                    if name == "_meta" {
                        return None;
                    }
                    value.as_object().map(|obj| (name.as_str(), obj))
                })
                .collect()
        })
        .unwrap_or_default();

    // Collect distinct host names in deterministic order with O(1) dedup.
    let mut seen: HashSet<&str> = HashSet::new();
    let mut names: Vec<&str> = Vec::new();
    if let Some(vars) = hostvars {
        for key in vars.keys() {
            if seen.insert(key.as_str()) {
                names.push(key.as_str());
            }
        }
    }
    // Iterate root's map in original order so host discovery order stays stable.
    if let Some(object) = root.as_object() {
        for (group_name, value) in object {
            if group_name == "_meta" {
                continue;
            }
            if let Some(hosts) = value.get("hosts").and_then(|hosts| hosts.as_array()) {
                for host in hosts.iter().filter_map(|host| host.as_str()) {
                    if seen.insert(host) {
                        names.push(host);
                    }
                }
            }
        }
    }

    // Build reverse child -> parent adjacency map once, then precompute
    // each host's full inherited group set in O(G * E + N * D).
    let mut parents: HashMap<&str, Vec<&str>> = HashMap::new();
    for (&group_name, group_obj) in &groups {
        if let Some(children) = group_obj.get("children").and_then(|c| c.as_array()) {
            for child in children.iter().filter_map(|c| c.as_str()) {
                parents.entry(child).or_default().push(group_name);
            }
        }
    }

    let mut host_groups: HashMap<&str, HashSet<&str>> = HashMap::with_capacity(names.len());
    for (&group_name, group_obj) in &groups {
        let Some(hosts) = group_obj.get("hosts").and_then(|h| h.as_array()) else {
            continue;
        };
        if hosts.is_empty() {
            continue;
        }
        let ancestors = collect_ancestors(group_name, &parents);
        if ancestors.is_empty() {
            continue;
        }
        for host in hosts.iter().filter_map(|h| h.as_str()) {
            let entry = host_groups.entry(host).or_default();
            entry.extend(ancestors.iter().copied());
        }
    }

    let empty = Map::new();
    names
        .into_iter()
        .map(|name| {
            let vars = hostvars
                .and_then(|vars| vars.get(name))
                .and_then(|vars| vars.as_object())
                .unwrap_or(&empty);

            let host = vars
                .get("ansible_host")
                .and_then(|host| host.as_str())
                .unwrap_or(name)
                .to_string();
            let port = vars
                .get("ansible_port")
                .and_then(|port| {
                    port.as_u64()
                        .and_then(|port| u16::try_from(port).ok())
                        .or_else(|| port.as_str().and_then(|port| port.parse().ok()))
                })
                .filter(|&port| port != 0);

            let mut tags: Vec<String> = host_groups
                .remove(name)
                .map(|set| set.into_iter().map(str::to_string).collect())
                .unwrap_or_default();
            tags.sort();
            let primary_group = tags.first().cloned();
            tags.push("ansible".to_string());

            DiscoveredHost {
                external_id: name.to_string(),
                name: name.to_string(),
                host,
                user: vars
                    .get("ansible_user")
                    .and_then(|user| user.as_str())
                    .map(|user| user.to_string()),
                port,
                key_path: vars
                    .get("ansible_ssh_private_key_file")
                    .and_then(|key| key.as_str())
                    .map(|key| key.to_string()),
                tags,
                provider_meta: Some(ProviderMeta {
                    provider: Some("ansible".to_string()),
                    pool: primary_group,
                    resource_kind: Some("host".to_string()),
                    resource_id: Some(name.to_string()),
                    ..Default::default()
                }),
                ..Default::default()
            }
        })
        .collect()
}

/// Collect `group` and all of its ancestor groups (cycle-safe), excluding the
/// synthetic `all` and `ungrouped` groups.
fn collect_ancestors<'a>(group: &'a str, parents: &HashMap<&'a str, Vec<&'a str>>) -> Vec<&'a str> {
    let mut visited: HashSet<&'a str> = HashSet::new();
    let mut stack = vec![group];
    let mut out = Vec::new();
    while let Some(cur) = stack.pop() {
        if !visited.insert(cur) {
            continue;
        }
        if cur != "all" && cur != "ungrouped" {
            out.push(cur);
        }
        if let Some(pars) = parents.get(cur) {
            for &parent in pars {
                if !visited.contains(parent) {
                    stack.push(parent);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_hostvars_and_nested_group_tags() {
        let value = json!({
            "_meta": {
                "hostvars": {
                    "web01": {
                        "ansible_host": "10.0.0.5",
                        "ansible_user": "deploy",
                        "ansible_port": 2222,
                        "ansible_ssh_private_key_file": "~/.ssh/id_ed25519"
                    }
                }
            },
            "all": { "children": ["prod"] },
            "prod": { "children": ["web"] },
            "web": { "hosts": ["web01", "db01"] },
            "ungrouped": {}
        });

        let hosts = parse_inventory(&value);
        assert_eq!(hosts.len(), 2);

        let web = hosts.iter().find(|host| host.name == "web01").unwrap();
        assert_eq!(web.external_id, "web01");
        assert_eq!(web.host, "10.0.0.5");
        assert_eq!(web.user.as_deref(), Some("deploy"));
        assert_eq!(web.port, Some(2222));
        assert_eq!(web.key_path.as_deref(), Some("~/.ssh/id_ed25519"));
        assert_eq!(web.tags, ["prod", "web", "ansible"]);
        let web_meta = web.provider_meta.as_ref().expect("ansible meta");
        assert_eq!(web_meta.provider.as_deref(), Some("ansible"));
        assert_eq!(web_meta.pool.as_deref(), Some("prod"));

        let db = hosts.iter().find(|host| host.name == "db01").unwrap();
        assert_eq!(db.host, "db01");
        assert_eq!(db.tags, ["prod", "web", "ansible"]);
    }

    #[test]
    fn rejects_out_of_range_numeric_ansible_port() {
        let value = json!({
            "_meta": {
                "hostvars": {
                    "wrapped": { "ansible_port": 65558 },
                    "zero": { "ansible_port": 0 },
                    "negative": { "ansible_port": -1 }
                }
            },
            "all": { "hosts": ["wrapped", "zero", "negative"] }
        });

        let hosts = parse_inventory(&value);
        for host in hosts {
            assert_eq!(
                host.port, None,
                "host {} should drop invalid port",
                host.name
            );
        }
    }

    #[test]
    fn handles_cyclic_and_diamond_group_graphs_without_duplicates() {
        let value = json!({
            "_meta": { "hostvars": { "app1": {} } },
            "region_eu": { "children": ["prod", "cycle_a"] },
            "prod": { "children": ["web", "api"] },
            "web": { "hosts": ["app1", "app2"] },
            "api": { "hosts": ["app1"] },
            "cycle_a": { "children": ["cycle_b"] },
            "cycle_b": { "children": ["cycle_a", "web"] }
        });

        let hosts = parse_inventory(&value);
        assert_eq!(hosts.len(), 2);

        let app1 = hosts.iter().find(|h| h.name == "app1").unwrap();
        assert_eq!(
            app1.tags,
            [
                "api",
                "cycle_a",
                "cycle_b",
                "prod",
                "region_eu",
                "web",
                "ansible"
            ]
        );

        let app2 = hosts.iter().find(|h| h.name == "app2").unwrap();
        assert_eq!(
            app2.tags,
            ["cycle_a", "cycle_b", "prod", "region_eu", "web", "ansible"]
        );
    }
}
