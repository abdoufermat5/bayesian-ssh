use super::TerraformProvider;
use crate::models::{DiscoveredHost, ProviderMeta, Source};
use crate::services::inventory::{InventoryProvider, config_str, expand_tilde, run_command};
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const TERRAFORM_TIMEOUT: Duration = Duration::from_secs(60);

impl InventoryProvider for TerraformProvider {
    fn fetch(&self, source: &Source) -> Result<Vec<DiscoveredHost>> {
        let user = config_str(&source.config, "user");
        let address = config_str(&source.config, "address").unwrap_or_else(|| "private".into());
        let raw = if let Some(path) = config_str(&source.config, "path") {
            let expanded = expand_tilde(&path);
            if expanded.is_dir() {
                run_terraform_show_in_dir(&expanded)?
            } else {
                std::fs::read_to_string(&expanded).with_context(|| {
                    format!("failed to read terraform state at {}", expanded.display())
                })?
            }
        } else {
            run_command(
                "terraform",
                &["show".into(), "-json".into()],
                "install Terraform CLI or pass --path to a .tfstate file",
            )?
        };
        let value: Value = serde_json::from_str(&raw).context("invalid Terraform state JSON")?;
        Ok(parse_terraform_state(&value, &address, user))
    }
}

fn run_terraform_show_in_dir(dir: &Path) -> Result<String> {
    let mut child = match Command::new("terraform")
        .current_dir(dir)
        .args(["show", "-json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            bail!("`terraform` not found in PATH — install Terraform CLI or pass a .tfstate file")
        }
        Err(e) => bail!(
            "failed to run `terraform show -json` in {}: {}",
            dir.display(),
            e
        ),
    };

    let mut stdout = child.stdout.take().expect("stdout is piped");
    let mut stderr = child.stderr.take().expect("stderr is piped");
    let out_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        buf
    });
    let err_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr.read_to_end(&mut buf);
        buf
    });

    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() >= TERRAFORM_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            let _ = out_reader.join();
            let _ = err_reader.join();
            bail!("`terraform show -json` timed out after 60s");
        }
        std::thread::sleep(Duration::from_millis(50));
    };

    let stdout = out_reader.join().unwrap_or_default();
    let stderr = err_reader.join().unwrap_or_default();
    if !status.success() {
        let stderr = String::from_utf8_lossy(&stderr);
        let stderr = stderr.trim();
        if stderr.is_empty() {
            bail!("`terraform show -json` exited with status {status}");
        }
        bail!("`terraform show -json` failed: {stderr}");
    }
    Ok(String::from_utf8_lossy(&stdout).into_owned())
}

fn collect_tf_module_resources<'a>(module: &'a Value, out: &mut Vec<&'a Value>) {
    if let Some(arr) = module.get("resources").and_then(Value::as_array) {
        out.extend(arr.iter());
    }
    if let Some(children) = module.get("child_modules").and_then(Value::as_array) {
        for child in children {
            collect_tf_module_resources(child, out);
        }
    }
}

pub(crate) fn parse_terraform_state(
    value: &Value,
    address: &str,
    user: Option<String>,
) -> Vec<DiscoveredHost> {
    let mut hosts = Vec::new();
    // Support both raw `.tfstate` (`resources`) and `terraform show -json`
    // (`values.root_module`, recursively walking `child_modules`).
    let mut resources: Vec<&Value> = Vec::new();
    if let Some(arr) = value.get("resources").and_then(Value::as_array) {
        resources.extend(arr.iter());
    } else if let Some(root_module) = value.pointer("/values/root_module") {
        collect_tf_module_resources(root_module, &mut resources);
    }

    for res in resources {
        let rtype = res.get("type").and_then(Value::as_str).unwrap_or_default();
        if !matches!(
            rtype,
            "aws_instance"
                | "google_compute_instance"
                | "azurerm_linux_virtual_machine"
                | "hcloud_server"
                | "digitalocean_droplet"
        ) {
            continue;
        }
        let rname = res.get("name").and_then(Value::as_str).unwrap_or("host");
        let instances: Vec<&Value> =
            if let Some(arr) = res.get("instances").and_then(Value::as_array) {
                arr.iter().filter_map(|i| i.get("attributes")).collect()
            } else if let Some(vals) = res.get("values") {
                vec![vals]
            } else {
                Vec::new()
            };

        for (idx, attrs) in instances.into_iter().enumerate() {
            let ip = pick_tf_ip(attrs, address);
            let Some(host_addr) = ip else { continue };
            let id = attrs
                .get("id")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{rtype}.{rname}.{idx}"));
            let name = attrs
                .pointer("/tags/Name")
                .and_then(Value::as_str)
                .or_else(|| attrs.get("name").and_then(Value::as_str))
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{rname}-{idx}"));
            let mut tags = vec!["terraform".to_string(), rtype.to_string()];
            if let Some(tag_obj) = attrs.get("tags").and_then(Value::as_object) {
                for (k, v) in tag_obj {
                    if let Some(vs) = v.as_str() {
                        tags.push(format!("{k}:{vs}"));
                    }
                }
            }
            hosts.push(DiscoveredHost {
                external_id: id.clone(),
                name,
                host: host_addr,
                user: user.clone(),
                tags,
                provider_meta: Some(ProviderMeta {
                    provider: Some("terraform".to_string()),
                    resource_kind: Some(rtype.to_string()),
                    resource_id: Some(id),
                    ..Default::default()
                }),
                ..Default::default()
            });
        }
    }
    hosts
}

fn pick_tf_ip(attrs: &Value, address: &str) -> Option<String> {
    let private = attrs
        .get("private_ip")
        .or_else(|| attrs.get("private_ip_address"))
        .or_else(|| attrs.get("ipv4_address_private"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let public = attrs
        .get("public_ip")
        .or_else(|| attrs.get("public_ip_address"))
        .or_else(|| attrs.get("ipv4_address"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    match address {
        "public" => public.or(private).map(str::to_owned),
        _ => private.or(public).map(str::to_owned),
    }
}
