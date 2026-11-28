//! Cloud-native SSH transport URI parsing and `ProxyCommand` builders.
//!
//! Allows zero-open-port connections through AWS SSM Session Manager, GCP IAP,
//! Cloudflare Access (`cloudflared`), and Azure Bastion by encoding the tunnel
//! specification in `Connection::bastion`:
//! - `ssm://[region][?profile=<aws-profile>]`
//! - `iap://<project>/<zone>`
//! - `cloudflared://` or `cf://`
//! - `az-bastion://<resource-group>/<bastion-name>`

use super::subprocess_impl::shell_quote;

/// Quote a value for OpenSSH `ProxyCommand` (shell quoting + `%` escaping).
fn proxy_quote(value: &str) -> String {
    shell_quote(value).replace('%', "%%")
}

/// Supported cloud-native tunnel transports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloudTransport {
    /// AWS Systems Manager Session Manager (`AWS-StartSSHSession`).
    AwsSsm {
        region: Option<String>,
        profile: Option<String>,
    },
    /// Google Cloud Identity-Aware Proxy TCP tunnel.
    GcpIap { project: String, zone: String },
    /// Cloudflare Access (`cloudflared access ssh`).
    CloudflareAccess,
    /// Azure Bastion native tunnel (`az network bastion tunnel`).
    AzureBastion {
        resource_group: String,
        bastion_name: String,
    },
}

impl CloudTransport {
    /// Parse a cloud transport URI from a connection's `bastion` field.
    /// Returns `None` for regular jump hostnames.
    pub fn parse(raw: &str) -> Option<Self> {
        let s = raw.trim();
        if let Some(rest) = s.strip_prefix("ssm://") {
            let (region_part, query_part) = match rest.split_once('?') {
                Some((r, q)) => (r, Some(q)),
                None => (rest, None),
            };
            let region = region_part.trim().trim_matches('/');
            let region = if region.is_empty() {
                None
            } else {
                Some(region.to_string())
            };
            let mut profile = None;
            if let Some(q) = query_part {
                for pair in q.split('&') {
                    if let Some((k, v)) = pair.split_once('=')
                        && k == "profile"
                        && !v.trim().is_empty()
                    {
                        profile = Some(v.trim().to_string());
                    }
                }
            }
            return Some(Self::AwsSsm { region, profile });
        }

        if let Some(rest) = s.strip_prefix("iap://") {
            let mut parts = rest.trim_matches('/').splitn(2, '/');
            let project = parts.next().unwrap_or("").trim();
            let zone = parts.next().unwrap_or("").trim();
            if !project.is_empty() && !zone.is_empty() {
                return Some(Self::GcpIap {
                    project: project.to_string(),
                    zone: zone.to_string(),
                });
            }
            return None;
        }

        if s == "cloudflared://"
            || s == "cf://"
            || s.starts_with("cloudflared://")
            || s.starts_with("cf://")
        {
            return Some(Self::CloudflareAccess);
        }

        if let Some(rest) = s.strip_prefix("az-bastion://") {
            let mut parts = rest.trim_matches('/').splitn(2, '/');
            let rg = parts.next().unwrap_or("").trim();
            let name = parts.next().unwrap_or("").trim();
            if !rg.is_empty() && !name.is_empty() {
                return Some(Self::AzureBastion {
                    resource_group: rg.to_string(),
                    bastion_name: name.to_string(),
                });
            }
            return None;
        }

        None
    }

    /// Required local CLI binary name and install hint for `bssh doctor`.
    pub fn required_binary(&self) -> (&'static str, &'static str) {
        match self {
            Self::AwsSsm { .. } => ("aws", "install the AWS CLI and session-manager-plugin"),
            Self::GcpIap { .. } => ("gcloud", "install the Google Cloud CLI"),
            Self::CloudflareAccess => ("cloudflared", "install cloudflared"),
            Self::AzureBastion { .. } => ("az", "install the Azure CLI with the bastion extension"),
        }
    }

    /// Build a shell-safe OpenSSH `ProxyCommand=` value for the given target host/port.
    pub fn proxy_command(&self, target_host: &str, target_port: u16) -> String {
        let safe_host = if shell_quote(target_host) == target_host {
            "%h".to_string()
        } else {
            proxy_quote(target_host)
        };
        let port_str = target_port.to_string();

        match self {
            Self::AwsSsm { region, profile } => {
                let mut cmd = format!(
                    "aws ssm start-session --target {safe_host} --document-name AWS-StartSSHSession --parameters portNumber=%p"
                );
                if let Some(r) = region {
                    cmd.push_str(&format!(" --region {}", proxy_quote(r)));
                }
                if let Some(p) = profile {
                    cmd.push_str(&format!(" --profile {}", proxy_quote(p)));
                }
                cmd
            }
            Self::GcpIap { project, zone } => {
                format!(
                    "gcloud compute start-iap-tunnel {safe_host} %p --listen-on-stdin --project {} --zone {}",
                    proxy_quote(project),
                    proxy_quote(zone),
                )
            }
            Self::CloudflareAccess => {
                format!("cloudflared access ssh --hostname {safe_host}")
            }
            Self::AzureBastion {
                resource_group,
                bastion_name,
            } => {
                format!(
                    "az network bastion tunnel --name {} --resource-group {} --target-resource-id {safe_host} --resource-port {port_str}",
                    proxy_quote(bastion_name),
                    proxy_quote(resource_group),
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::CloudTransport;

    #[test]
    fn parse_and_build_cloud_proxy_commands() {
        let ssm = CloudTransport::parse("ssm://eu-west-1?profile=prod").unwrap();
        let cmd = ssm.proxy_command("i-0123456789abcdef0", 22);
        assert!(cmd.contains("aws ssm start-session --target %h"));
        assert!(cmd.contains("--region eu-west-1"));
        assert!(cmd.contains("--profile prod"));

        let iap = CloudTransport::parse("iap://my-proj/europe-west1-b").unwrap();
        let cmd = iap.proxy_command("web-1", 22);
        assert!(cmd.contains("gcloud compute start-iap-tunnel %h %p --listen-on-stdin"));
        assert!(cmd.contains("--project my-proj --zone europe-west1-b"));

        let cf = CloudTransport::parse("cloudflared://").unwrap();
        assert_eq!(
            cf.proxy_command("ssh.example.com", 22),
            "cloudflared access ssh --hostname %h"
        );

        let az = CloudTransport::parse("az-bastion://rg-prod/bastion-eu").unwrap();
        let cmd = az.proxy_command("/subscriptions/1/vm", 22);
        assert!(
            cmd.contains("az network bastion tunnel --name bastion-eu --resource-group rg-prod")
        );

        // Plain jump hostname is not a cloud transport.
        assert!(CloudTransport::parse("jump.example.com").is_none());
    }
}
