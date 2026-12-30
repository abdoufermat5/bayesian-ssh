//! Hypervisor and infrastructure secret redaction layered on top of [`SecretRedactor`].

use crate::services::ai::redact::SecretRedactor;
use crate::services::ai::types::{RedactRules, Redaction, Redactor};
use regex::{Captures, Regex, RegexSet};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::LazyLock;

const MARKER_PREFIX: &str = "«redacted:";
const IDX_PVE_API_TOKEN: usize = 0;
const IDX_VMWARE_SESSION: usize = 1;
const IDX_DB_URL_CREDENTIALS: usize = 2;
const IDX_JWT_EXTENDED: usize = 3;

/// Output of [`redact_for_llm`], combining core [`SecretRedactor`] findings with
/// hypervisor/infrastructure pre-dispatch redactions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedactedPayload {
    pub text: String,
    pub redactions: Vec<Redaction>,
    pub extra_redactions: usize,
}

impl RedactedPayload {
    /// Total number of secret matches removed across both redaction stages.
    pub fn total_redactions(&self) -> usize {
        self.redactions.iter().map(|r| r.count).sum()
    }
}

struct ExtraPatterns {
    pve_api_token: Option<Regex>,
    vmware_session: Option<Regex>,
    jwt_extended: Option<Regex>,
    db_url_credentials: Option<Regex>,
    prefilter: Option<RegexSet>,
}

static EXTRA_PATTERNS: LazyLock<ExtraPatterns> = LazyLock::new(|| {
    const PVE_API_TOKEN: &str = r#"(?i)(?P<pre>\bPVEAPIToken\s*[:=]\s*)(?P<value>[^\s"'`,;]+)"#;
    const VMWARE_SESSION: &str = r#"(?i)(?P<pre>\bvmware-api-session-id\s*[:=]\s*)(?P<q>["']?)(?P<value>[^\s"'`,;]+)(?P<postq>["']?)"#;
    const DB_URL_CREDENTIALS: &str = r"(?i)\b(?P<scheme>postgres(?:ql)?|mysql|mariadb|redis(?:s)?)://(?P<user>[^\s:/@]*):(?P<pass>[^\s@/]{1,256})@";
    const JWT_EXTENDED: &str = r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}(?:\.[A-Za-z0-9_-]{4,})?";

    ExtraPatterns {
        // Sweeps full Proxmox API tokens (`user@realm!id=uuid`), including partial
        // markers left when the core `key_value` rule catches only the first `=`.
        pve_api_token: Regex::new(PVE_API_TOKEN).ok(),
        vmware_session: Regex::new(VMWARE_SESSION).ok(),
        // Catches 2-part or non-`eyJ`-payload JWTs missed by the stricter core rule.
        jwt_extended: Regex::new(JWT_EXTENDED).ok(),
        // Catches empty-user URLs such as `redis://:password@host` as well as standard DB URLs.
        db_url_credentials: Regex::new(DB_URL_CREDENTIALS).ok(),
        prefilter: RegexSet::new([
            PVE_API_TOKEN,
            VMWARE_SESSION,
            DB_URL_CREDENTIALS,
            JWT_EXTENDED,
        ])
        .ok(),
    }
});

/// Redact `text` with [`SecretRedactor`] followed by hypervisor/infra patterns.
///
/// Idempotent: applying this function a second time changes nothing and reports
/// zero additional redactions.
pub fn redact_for_llm(text: &str, vault_secrets: &[String]) -> RedactedPayload {
    let rules = RedactRules {
        vault_secrets: true,
        patterns: "default".into(),
    };
    let core = SecretRedactor::new(vault_secrets.to_vec(), &rules);
    let (core_text, core_redactions) = core.redact(text);

    let mut counts: BTreeMap<String, usize> = core_redactions
        .into_iter()
        .map(|r| (r.kind, r.count))
        .collect();
    let mut extra_redactions = 0usize;
    let mut out = Cow::Borrowed(core_text.as_str());
    let patterns = &*EXTRA_PATTERNS;

    let matched = patterns.prefilter.as_ref().map(|set| set.matches(&out));
    let hit = |idx: usize| matched.as_ref().is_none_or(|m| m.matched(idx));

    if hit(IDX_PVE_API_TOKEN)
        && let Some(re) = patterns.pve_api_token.as_ref()
    {
        let marker = "«redacted:pve-api-token»";
        let replaced = re.replace_all(&out, |caps: &Captures<'_>| {
            if &caps["value"] == marker {
                return caps[0].to_string();
            }
            extra_redactions += 1;
            *counts.entry("pve-api-token".into()).or_insert(0) += 1;
            format!("{}{marker}", &caps["pre"])
        });
        if let Cow::Owned(s) = replaced {
            out = Cow::Owned(s);
        }
    }

    if hit(IDX_VMWARE_SESSION)
        && let Some(re) = patterns.vmware_session.as_ref()
    {
        let marker = "«redacted:vmware-session-id»";
        let replaced = re.replace_all(&out, |caps: &Captures<'_>| {
            if caps["value"].starts_with(MARKER_PREFIX) {
                return caps[0].to_string();
            }
            extra_redactions += 1;
            *counts.entry("vmware-session-id".into()).or_insert(0) += 1;
            format!("{}{}{marker}{}", &caps["pre"], &caps["q"], &caps["postq"])
        });
        if let Cow::Owned(s) = replaced {
            out = Cow::Owned(s);
        }
    }

    if hit(IDX_DB_URL_CREDENTIALS)
        && let Some(re) = patterns.db_url_credentials.as_ref()
    {
        let marker = "«redacted:db-url-credentials»";
        let replaced = re.replace_all(&out, |caps: &Captures<'_>| {
            if caps["pass"].starts_with(MARKER_PREFIX) {
                return caps[0].to_string();
            }
            extra_redactions += 1;
            *counts.entry("db-url-credentials".into()).or_insert(0) += 1;
            format!("{}://{}:{marker}@", &caps["scheme"], &caps["user"])
        });
        if let Cow::Owned(s) = replaced {
            out = Cow::Owned(s);
        }
    }

    if hit(IDX_JWT_EXTENDED)
        && let Some(re) = patterns.jwt_extended.as_ref()
    {
        let marker = "«redacted:jwt»";
        let replaced = re.replace_all(&out, |_caps: &Captures<'_>| {
            extra_redactions += 1;
            *counts.entry("jwt".into()).or_insert(0) += 1;
            marker.to_string()
        });
        if let Cow::Owned(s) = replaced {
            out = Cow::Owned(s);
        }
    }

    let redactions = counts
        .into_iter()
        .map(|(kind, count)| Redaction { kind, count })
        .collect();

    let final_text = match out {
        Cow::Borrowed(_) => core_text,
        Cow::Owned(s) => s,
    };

    RedactedPayload {
        text: final_text,
        redactions,
        extra_redactions,
    }
}
