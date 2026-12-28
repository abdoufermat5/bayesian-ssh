//! Shared types and traits for bssh AI.
//!
//! Every part of `services::ai` codes against these. Changing a public item
//! here is a contract change: say so in the PR description.

mod approvals;
mod policy;
mod tools;

pub use approvals::*;
pub use policy::*;
pub use tools::*;

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

// ---------------------------------------------------------------- analysis

/// Risk tags produced by the command analyzer (design 6.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RiskTag {
    Read,
    Write,
    ServiceChange,
    Destructive,
    Privilege,
    Network,
    ExfilRisk,
    Unknown,
}

/// One simple command found in the AST, after unwrapping `sudo`, `env`, `sh -c`...
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimpleCommand {
    /// Program as written (`systemctl`, `/usr/bin/cat`).
    pub program: String,
    pub args: Vec<String>,
    /// Wrappers peeled off, outermost first (`["sudo", "timeout"]`).
    pub wrappers: Vec<String>,
    /// Redirection targets written to (`> /etc/x`, `>> log`).
    pub writes_to: Vec<String>,
    /// Redirection targets read from (`< /etc/x`, `0< f`, `<> f`), including redirections
    /// on the groups that enclose the command.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reads_from: Vec<String>,
    /// Arguments the shell expands as globs before the command sees them (`/etc/sha*`).
    /// A quoted `'*.log'` is not listed: the command receives it verbatim.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub glob_args: Vec<String>,
    /// Directory a literal absolute `cd`/`pushd` earlier on the same command line changed
    /// to, so relative arguments resolve against it (`cd /etc && cat shadow`). `None` when
    /// no such `cd` was seen; a `cd` whose target is only known at run time makes the
    /// analysis `unknown` instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    pub tags: BTreeSet<RiskTag>,
    /// Rule that classified it, for `bssh ai explain`.
    pub rule: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Analysis {
    pub commands: Vec<SimpleCommand>,
    /// Union of every command's tags.
    pub tags: BTreeSet<RiskTag>,
    /// Set when the command can't be fully analyzed (parse error, eval, obfuscation...).
    /// Implies `RiskTag::Unknown` in `tags`.
    pub unknown_reason: Option<String>,
}

impl Analysis {
    pub fn is_read_only(&self) -> bool {
        self.unknown_reason.is_none() && self.tags.iter().all(|t| *t == RiskTag::Read)
    }
}

pub trait Analyzer: Send + Sync {
    fn analyze(&self, command: &str) -> Analysis;
}

// ---------------------------------------------------------------- redaction

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Redaction {
    /// Kind shown in the replacement marker, e.g. `aws-key`, `private-key`, `vault-secret`.
    pub kind: String,
    pub count: usize,
}

pub trait Redactor: Send + Sync {
    /// Returns the redacted text (markers look like `«redacted:aws-key»`) and what was removed.
    fn redact(&self, text: &str) -> (String, Vec<Redaction>);
}
