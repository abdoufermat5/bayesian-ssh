/// One concrete `Host` alias from an OpenSSH config file.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct ParsedHost {
    pub alias: String,
    pub hostname: Option<String>,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub identity_file: Option<String>,
    /// Raw `ProxyJump` value (first one wins), e.g. `user@bastion:2222,hop2`.
    pub proxy_jump: Option<String>,
    /// Raw `ProxyCommand` value (first one wins).
    pub proxy_command: Option<String>,
}

/// Parse the subset of ssh_config(5) that maps onto a connection.
///
/// Follows OpenSSH lexing rules: keywords are case-insensitive, the value may
/// be separated by whitespace or `=`, values may be double-quoted, and the
/// first value seen for a keyword wins. A `Host` line with several patterns
/// yields one entry per concrete (non-wildcard, non-negated) alias. `Match`
/// blocks end the current `Host` block so their directives are not
/// misattributed to it.
pub(crate) fn parse_ssh_config(content: &str) -> Vec<ParsedHost> {
    let mut hosts: Vec<ParsedHost> = Vec::new();
    // Index range in `hosts` covered by the current Host block.
    let mut block: Option<std::ops::Range<usize>> = None;

    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }

        let (keyword, value) = match line.find(|c: char| c.is_whitespace() || c == '=') {
            Some(i) => {
                let rest = line[i..].trim_start();
                let rest = rest.strip_prefix('=').unwrap_or(rest).trim();
                (&line[..i], rest)
            }
            None => (line, ""),
        };
        let keyword = keyword.to_ascii_lowercase();
        let value = value
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .unwrap_or(value);

        match keyword.as_str() {
            "host" => {
                let start = hosts.len();
                hosts.extend(
                    value
                        .split_whitespace()
                        .filter(|p| !p.starts_with('!') && !p.contains(['*', '?']))
                        .map(|p| ParsedHost {
                            alias: p.to_string(),
                            ..Default::default()
                        }),
                );
                block = Some(start..hosts.len());
            }
            "match" => block = None,
            _ => {
                let Some(range) = block.clone() else {
                    continue;
                };
                for host in &mut hosts[range] {
                    match keyword.as_str() {
                        "hostname" => {
                            host.hostname.get_or_insert_with(|| value.to_string());
                        }
                        "user" => {
                            host.user.get_or_insert_with(|| value.to_string());
                        }
                        "port" => {
                            if host.port.is_none() {
                                host.port = value.parse::<u16>().ok().filter(|&p| p != 0);
                            }
                        }
                        "identityfile" => {
                            host.identity_file.get_or_insert_with(|| value.to_string());
                        }
                        "proxyjump" => {
                            host.proxy_jump.get_or_insert_with(|| value.to_string());
                        }
                        "proxycommand" => {
                            host.proxy_command.get_or_insert_with(|| value.to_string());
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    hosts
}
