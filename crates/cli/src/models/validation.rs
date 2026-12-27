//! Field validation shared by every path that stores a connection (CLI
//! add/edit/import and the desktop GUI). Values end up in an ssh argv, so a
//! leading '-' or shell metacharacters must never get through.

const INVALID_HOST_CHARS: &[char] = &[
    ' ', '\t', '\n', '\r', '\'', '"', '`', '$', ';', '&', '|', '<', '>', '(', ')', '{', '}', '*',
    '?', '!', '#', '~', '\\', '/', ',', '=', '%', '@',
];
const INVALID_USER_CHARS: &[char] = &[
    ' ', '\t', '\n', '\r', '\'', '"', '`', '$', ';', '&', '|', '<', '>', '(', ')', '{', '}', '*',
    '?', '!', '#', '~', '\\', '/', '@',
];
const CONSOLE_URI_SCHEMES: &[&str] = &["pve://", "vsphere://", "docker://", "k8s://", "ssm://"];

/// Whether `value` starts with a recognized console URI scheme.
pub fn is_console_uri(value: &str) -> bool {
    let trimmed = value.trim();
    CONSOLE_URI_SCHEMES.iter().any(|s| trimmed.starts_with(s))
}

/// Validate a console URI (`pve://`, `vsphere://`, `docker://`, `k8s://`, `ssm://`).
///
/// # Errors
///
/// Returns a [`ValidationError`] if the URI is empty, too long, uses an unknown
/// scheme, contains control/whitespace/shell metacharacters, or contains `..`
/// path traversal segments.
pub fn validate_console_uri(field: &str, label: &'static str) -> Result<(), ValidationError> {
    let trimmed = field.trim();
    if trimmed.is_empty() {
        return Err(ValidationError::Empty { label });
    }
    if trimmed.len() > 512 {
        return Err(ValidationError::TooLong { label, max: 512 });
    }
    let Some(rest) = CONSOLE_URI_SCHEMES
        .iter()
        .find_map(|scheme| trimmed.strip_prefix(scheme))
    else {
        return Err(ValidationError::InvalidChars { label });
    };
    if rest.is_empty() {
        return Err(ValidationError::Empty { label });
    }
    if trimmed.chars().any(char::is_control) {
        return Err(ValidationError::InvalidControl { label });
    }
    if trimmed.chars().any(|c| {
        c.is_whitespace()
            || matches!(
                c,
                '\'' | '"'
                    | '`'
                    | '$'
                    | ';'
                    | '&'
                    | '|'
                    | '<'
                    | '>'
                    | '('
                    | ')'
                    | '{'
                    | '}'
                    | '*'
                    | '!'
                    | '#'
                    | '\\'
            )
    }) {
        return Err(ValidationError::InvalidChars { label });
    }
    if rest.split(['/', '?', '&', '=']).any(|seg| seg == "..") {
        return Err(ValidationError::InvalidChars { label });
    }
    Ok(())
}

/// Why a connection field failed validation. The [`std::fmt::Display`]
/// messages are shown to users as they are.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ValidationError {
    #[error("{label} cannot be empty.")]
    Empty { label: &'static str },
    #[error("{label} is too long (max {max} characters).")]
    TooLong { label: &'static str, max: usize },
    #[error("{label} cannot start with '-'.")]
    StartsWithDash { label: &'static str },
    #[error("{label} has an invalid bracketed IPv6 literal.")]
    InvalidBracketedIpv6 { label: &'static str },
    #[error(
        "{label} contains invalid characters (spaces, quotes, shell metacharacters, or '@' are not allowed)."
    )]
    InvalidChars { label: &'static str },
    #[error("{label} contains invalid control characters.")]
    InvalidControl { label: &'static str },
    #[error("Key path is too long.")]
    KeyPathTooLong,
    #[error("Key path contains invalid characters.")]
    KeyPathInvalidChars,
}

fn validate_host_field(
    field: &str,
    label: &'static str,
    allow_ipv6_brackets: bool,
) -> Result<(), ValidationError> {
    let trimmed = field.trim();
    if trimmed.is_empty() {
        return Err(ValidationError::Empty { label });
    }
    if is_console_uri(trimmed) {
        return validate_console_uri(trimmed, label);
    }
    if trimmed.len() > 253 {
        return Err(ValidationError::TooLong { label, max: 253 });
    }
    // A leading '-' would be parsed by ssh as an option (e.g. "-oProxyCommand=…").
    if trimmed.starts_with('-') {
        return Err(ValidationError::StartsWithDash { label });
    }
    let mut chars = trimmed.chars().peekable();
    // Allow a leading '[' for bracketed IPv6 literals, e.g. [::1] or [fe80::1%eth0].
    if allow_ipv6_brackets && chars.peek() == Some(&'[') {
        let inner = trimmed
            .strip_suffix(']')
            .map(|s| &s[1..])
            .filter(|s| !s.is_empty())
            .ok_or(ValidationError::InvalidBracketedIpv6 { label })?;
        if !inner
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '.' | '%' | '_' | '-'))
        {
            return Err(ValidationError::InvalidBracketedIpv6 { label });
        }
        return Ok(());
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() || INVALID_HOST_CHARS.contains(&c))
    {
        return Err(ValidationError::InvalidChars { label });
    }
    Ok(())
}

pub(crate) fn validate_user_field(field: &str, label: &'static str) -> Result<(), ValidationError> {
    let trimmed = field.trim();
    if trimmed.is_empty() {
        return Err(ValidationError::Empty { label });
    }
    if trimmed.len() > 64 {
        return Err(ValidationError::TooLong { label, max: 64 });
    }
    if trimmed.starts_with('-') {
        return Err(ValidationError::StartsWithDash { label });
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() || INVALID_USER_CHARS.contains(&c))
    {
        return Err(ValidationError::InvalidChars { label });
    }
    Ok(())
}

fn validate_key_path_field(field: Option<&str>) -> Result<(), ValidationError> {
    let Some(path) = field else {
        return Ok(());
    };
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    if trimmed.len() > 4096 {
        return Err(ValidationError::KeyPathTooLong);
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() || c == '\'' || c == '"' || c == '`' || c == '$')
    {
        return Err(ValidationError::KeyPathInvalidChars);
    }
    Ok(())
}

fn validate_azure_resource_id(field: &str, label: &'static str) -> Result<(), ValidationError> {
    let trimmed = field.trim();
    if trimmed.is_empty() {
        return Err(ValidationError::Empty { label });
    }
    if trimmed.len() > 512 {
        return Err(ValidationError::TooLong { label, max: 512 });
    }
    if trimmed.starts_with('-') {
        return Err(ValidationError::StartsWithDash { label });
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() || (c != '/' && INVALID_HOST_CHARS.contains(&c)))
    {
        return Err(ValidationError::InvalidChars { label });
    }
    Ok(())
}

pub(crate) fn validate_bastion_field(field: &str) -> Result<(), ValidationError> {
    let label = "Bastion host";
    let trimmed = field.trim();
    if trimmed.is_empty() {
        return Err(ValidationError::Empty { label });
    }
    if trimmed.len() > 253 {
        return Err(ValidationError::TooLong { label, max: 253 });
    }
    if trimmed.chars().any(char::is_control) {
        return Err(ValidationError::InvalidControl { label });
    }

    if let Some(cloud) = crate::services::transport::cloud::CloudTransport::parse(trimmed) {
        use crate::services::transport::cloud::CloudTransport;
        match cloud {
            CloudTransport::AwsSsm { region, profile } => {
                // Reject unexpected shell characters in the raw query string as well.
                if trimmed.chars().any(|c| {
                    matches!(
                        c,
                        ' ' | '\t'
                            | '\''
                            | '"'
                            | '`'
                            | '$'
                            | ';'
                            | '|'
                            | '<'
                            | '>'
                            | '('
                            | ')'
                            | '{'
                            | '}'
                            | '\\'
                    )
                }) {
                    return Err(ValidationError::InvalidChars { label });
                }
                if let Some(r) = region {
                    validate_host_field(&r, label, false)?;
                }
                if let Some(p) = profile {
                    validate_host_field(&p, label, false)?;
                }
                return Ok(());
            }
            CloudTransport::GcpIap { project, zone } => {
                validate_host_field(&project, label, false)?;
                validate_host_field(&zone, label, false)?;
                return Ok(());
            }
            CloudTransport::CloudflareAccess => {
                if trimmed == "cloudflared://" || trimmed == "cf://" {
                    return Ok(());
                }
                return Err(ValidationError::InvalidChars { label });
            }
            CloudTransport::AzureBastion {
                resource_group,
                bastion_name,
            } => {
                validate_host_field(&resource_group, label, false)?;
                validate_host_field(&bastion_name, label, false)?;
                return Ok(());
            }
        }
    }

    validate_host_field(trimmed, label, true)
}

/// Validate a connection's fields before they are stored or reach an ssh argv.
///
/// # Errors
///
/// The first field that fails, as a [`ValidationError`].
pub fn validate_connection_fields(
    name: &str,
    host: &str,
    user: &str,
    bastion: Option<&str>,
    bastion_user: Option<&str>,
    key_path: Option<&str>,
) -> Result<(), ValidationError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(ValidationError::Empty { label: "Name" });
    }
    if name.len() > 128 {
        return Err(ValidationError::TooLong {
            label: "Name",
            max: 128,
        });
    }
    if name.chars().any(|c| c.is_control()) {
        return Err(ValidationError::InvalidControl { label: "Name" });
    }

    let is_azure_bastion = bastion.is_some_and(|b| {
        matches!(
            crate::services::transport::cloud::CloudTransport::parse(b),
            Some(crate::services::transport::cloud::CloudTransport::AzureBastion { .. })
        )
    });
    if is_azure_bastion {
        validate_azure_resource_id(host, "Host")?;
    } else {
        validate_host_field(host, "Host", true)?;
    }
    validate_user_field(user, "User")?;

    if let Some(b) = bastion {
        validate_bastion_field(b)?;
    }
    if let Some(bu) = bastion_user {
        validate_user_field(bu, "Bastion user")?;
    }
    validate_key_path_field(key_path)
}

impl super::Connection {
    /// Validate this connection's fields; see [`validate_connection_fields`].
    ///
    /// # Errors
    ///
    /// The first field that fails, as a [`ValidationError`].
    pub fn validate(&self) -> Result<(), ValidationError> {
        validate_connection_fields(
            &self.name,
            &self.host,
            &self.user,
            self.bastion.as_deref(),
            self.bastion_user.as_deref(),
            self.key_path.as_deref(),
        )?;
        if let Some(uri) = self.console_uri.as_deref()
            && !uri.trim().is_empty()
        {
            validate_console_uri(uri, "Console URI")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_option_like_user_and_host() {
        assert!(validate_user_field("-oProxyCommand=reboot", "User").is_err());
        assert!(validate_host_field("-oProxyCommand", "Host", true).is_err());
        assert!(validate_user_field("deploy", "User").is_ok());
        assert!(validate_host_field("db-1.example.com", "Host", true).is_ok());
    }

    #[test]
    fn bracketed_ipv6_content_is_checked() {
        assert!(validate_host_field("[::1]", "Host", true).is_ok());
        assert!(validate_host_field("[fe80::1%eth0]", "Host", true).is_ok());
        assert!(validate_host_field("[]", "Host", true).is_err());
        assert!(validate_host_field("[::1;touch /tmp/x]", "Host", true).is_err());
        assert!(validate_host_field("[::1", "Host", true).is_err());
    }

    #[test]
    fn validates_cloud_transport_bastion_uris() {
        assert!(
            validate_connection_fields(
                "ssm-box",
                "i-0123456789abcdef0",
                "ec2-user",
                Some("ssm://eu-west-1?profile=prod"),
                None,
                None,
            )
            .is_ok()
        );
        assert!(
            validate_connection_fields(
                "ssm-default",
                "i-0123456789abcdef0",
                "ec2-user",
                Some("ssm://"),
                None,
                None,
            )
            .is_ok()
        );
        assert!(
            validate_connection_fields(
                "iap-box",
                "web-1",
                "ubuntu",
                Some("iap://my-proj/europe-west1-b"),
                None,
                None,
            )
            .is_ok()
        );
        assert!(
            validate_connection_fields(
                "cf-box",
                "ssh.example.com",
                "deploy",
                Some("cloudflared://"),
                None,
                None,
            )
            .is_ok()
        );
        assert!(
            validate_connection_fields(
                "az-box",
                "/subscriptions/sub-1/resourceGroups/rg-prod/providers/Microsoft.Compute/virtualMachines/vm-1",
                "azureuser",
                Some("az-bastion://rg-prod/bastion-eu"),
                None,
                None,
            )
            .is_ok()
        );
        // Reject shell injection inside cloud URIs.
        assert!(
            validate_connection_fields(
                "bad-ssm",
                "i-123",
                "ec2-user",
                Some("ssm://eu-west-1?profile=prod;id"),
                None,
                None,
            )
            .is_err()
        );
        assert!(
            validate_connection_fields(
                "bad-cf",
                "ssh.example.com",
                "deploy",
                Some("cloudflared://evil"),
                None,
                None,
            )
            .is_err()
        );
    }

    #[test]
    fn validates_console_uris_and_rejects_injection_and_traversal() {
        for valid in [
            "pve://cluster1/pve-node-1/qemu/104",
            "vsphere://vcenter.local/vm/vm-42",
            "docker://host1/container-abc",
            "k8s://prod/api-pod-0?container=app",
            "ssm://i-0123456789abcdef0?region=eu-west-1",
        ] {
            assert!(is_console_uri(valid), "expected console URI: {valid}");
            assert!(
                validate_console_uri(valid, "Console URI").is_ok(),
                "expected valid console URI: {valid}"
            );
            assert!(
                validate_connection_fields("vm", valid, "root", None, None, None).is_ok(),
                "expected valid host console URI: {valid}"
            );
        }

        assert!(!is_console_uri("10.0.0.5"));
        assert!(!is_console_uri("ssh://example.com"));

        for invalid in [
            "",
            "pve://",
            "ssh://host/path",
            "pve://node/qemu/104;id",
            "pve://node/qemu/104$(whoami)",
            "docker://host/`id`",
            "k8s://ns/pod with space",
            "vsphere://vcenter/vm/'evil'",
            "pve://node/../../etc/passwd",
            "k8s://ns/pod?container=..",
            "pve://node\\evil",
            "pve://node/qemu/104|cat",
            "pve://node/qemu/104&bg",
            "pve://node/qemu/104#frag",
            "pve://node/qemu/104!bang",
            "pve://node/qemu/104*glob",
        ] {
            assert!(
                validate_console_uri(invalid, "Console URI").is_err(),
                "expected rejected console URI: {invalid:?}"
            );
        }

        let too_long = format!("pve://{}", "a".repeat(510));
        assert!(validate_console_uri(&too_long, "Console URI").is_err());

        let mut conn =
            super::super::Connection::new("vm".into(), "10.0.0.5".into(), "root".into(), 22);
        conn.console_uri = Some("pve://node/qemu/104;id".into());
        assert!(conn.validate().is_err());
        conn.console_uri = Some("pve://node/qemu/104".into());
        assert!(conn.validate().is_ok());
    }
}
