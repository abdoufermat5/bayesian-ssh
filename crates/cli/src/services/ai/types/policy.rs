use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------- policy

/// Approval tiers (design 6.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Tier {
    /// MCP elicitation through the agent's client (T1). Opt-in, non-prod only.
    InClient,
    /// Desktop app, `bssh ai approve`, Teams admin devices (T2).
    OutOfBand,
    /// Two T2 approvals (T3, Teams).
    TwoPerson,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "kebab-case")]
pub enum Decision {
    Allow { reason: String },
    Ask { tier: Tier, reason: String },
    Deny { reason: String },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Profile {
    #[default]
    Observe,
    Operate,
    Oncall,
    Yolo,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scope {
    /// Hosts carrying any of these tags are in scope. Empty = no host. Only trusted tags
    /// count ([`HostFacts::tags_trusted`]).
    pub tags: Vec<String>,
    /// Extra hosts by connection name.
    pub hosts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ApprovalRules {
    /// Tier used for anything that asks, unless a tag rule below applies.
    pub default: Tier,
    /// Tags where T1 (in-client) is allowed for low-risk reversible changes. Only trusted
    /// tags count ([`HostFacts::tags_trusted`]).
    pub in_client: Vec<String>,
    /// Tags that need T3. Every tag counts, trusted or not.
    pub two_person: Vec<String>,
    /// Connection-name globs that need T3, checked alongside `two_person`. Tags on a
    /// source-managed connection can be removed by whoever edits that source, so a
    /// host-name rule is the way to make two-person approval stick.
    pub two_person_hosts: Vec<String>,
}

impl Default for ApprovalRules {
    fn default() -> Self {
        Self {
            default: Tier::OutOfBand,
            in_client: Vec::new(),
            two_person: Vec::new(),
            two_person_hosts: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Budgets {
    pub calls_per_min: u32,
    pub changes_per_run: u32,
    /// Humantime-style duration, e.g. `"2h"`.
    pub run_ttl: String,
    /// Denials within one minute that trip the circuit breaker.
    pub max_denials_per_min: u32,
}

impl Default for Budgets {
    fn default() -> Self {
        Self {
            calls_per_min: 30,
            changes_per_run: 10,
            run_ttl: "2h".into(),
            max_denials_per_min: 5,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RedactRules {
    pub vault_secrets: bool,
    /// `"default"` or `"off"`.
    pub patterns: String,
}

impl Default for RedactRules {
    fn default() -> Self {
        Self {
            vault_secrets: true,
            patterns: "default".into(),
        }
    }
}

/// A named agent policy (design 6.4). Lives in `config.json` under `ai.policies`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Policy {
    pub profile: Profile,
    pub scope: Scope,
    pub approval: ApprovalRules,
    pub read_paths: Vec<String>,
    pub deny_paths: Vec<String>,
    pub write_paths: Vec<String>,
    /// Matched on the AST, not the raw text.
    pub deny: Vec<String>,
    pub budgets: Budgets,
    pub redact: RedactRules,
    /// Opt-in flag allowing loopback-only ephemeral tunnels (`open_tunnel` / `close_tunnel`).
    /// Defaults to `false` across all profiles.
    #[serde(default)]
    pub allow_tunnels: bool,
}

/// What the policy engine knows about the target host.
///
/// Tags appear twice over: [`HostFacts::tags`] holds every tag from any source and is what
/// tightening rules (`approval.two_person`) read; only [`HostFacts::tags_trusted`] tags may
/// relax a decision (scope by tag, `approval.in_client`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostFacts {
    pub name: String,
    pub tags: Vec<String>,
    /// True when bssh owns the tags: a connection added by hand, or a source listed in
    /// `ai.trusted_tag_sources`. Tags from a Teams vault or a cloud inventory can be
    /// changed by people outside the policy, so by default they only tighten.
    #[serde(default)]
    pub tags_trusted: bool,
    /// Inventory source the tags came from, named when a tag was ignored.
    #[serde(default)]
    pub tag_source: Option<String>,
    pub enforcement: Enforcement,
    /// Why enforcement could not be probed, when that happened. The host is treated as
    /// having no jail and no certificates for this call, and probed again next call.
    #[serde(default)]
    pub probe_error: Option<String>,
}

/// How strongly a host is enforced (design 7).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Enforcement {
    pub jail: JailKind,
    /// Host trusts the bssh CA, so per-step forced-command certificates work.
    pub certificates: bool,
    /// The `bssh-agent` user exists.
    pub agent_user: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum JailKind {
    Landlock,
    Bubblewrap,
    #[default]
    None,
}

impl JailKind {
    /// Name used in messages: `landlock`, `bubblewrap` or `none`.
    pub fn as_str(self) -> &'static str {
        match self {
            JailKind::Landlock => "landlock",
            JailKind::Bubblewrap => "bubblewrap",
            JailKind::None => "none",
        }
    }
}
