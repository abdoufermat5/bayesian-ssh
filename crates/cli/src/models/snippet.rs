use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Risk classification for a saved snippet or runbook.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SnippetRisk {
    #[default]
    Readonly,
    Mutating,
    Destructive,
}

impl SnippetRisk {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Readonly => "readonly",
            Self::Mutating => "mutating",
            Self::Destructive => "destructive",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "readonly" | "read-only" | "read_only" | "safe" => Some(Self::Readonly),
            "mutating" | "mutate" | "write" => Some(Self::Mutating),
            "destructive" | "danger" | "dangerous" => Some(Self::Destructive),
            _ => None,
        }
    }
}

impl std::fmt::Display for SnippetRisk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Typed parameter declaration for a `{{name}}` placeholder inside a snippet body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetParam {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub default: Option<String>,
    #[serde(default = "default_required")]
    pub required: bool,
    #[serde(default)]
    pub choices: Vec<String>,
    /// When `false` (default), values are POSIX-single-quoted on substitution.
    /// When `true`, raw text is interpolated and flagged with a UI/CLI warning.
    #[serde(default)]
    pub raw: bool,
}

fn default_required() -> bool {
    true
}

/// Persistent reusable command or lightweight multi-step runbook.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snippet {
    pub id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub body: String,
    #[serde(default)]
    pub params: Vec<SnippetParam>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub risk: SnippetRisk,
    #[serde(default)]
    pub usage_count: u64,
    #[serde(default)]
    pub last_used: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Snippet {
    pub fn new(
        name: String,
        body: String,
        description: Option<String>,
        params: Vec<SnippetParam>,
        tags: Vec<String>,
        risk: SnippetRisk,
    ) -> Self {
        let now = Utc::now();
        Self {
            id: Uuid::new_v4(),
            name,
            description,
            body,
            params,
            tags,
            risk,
            usage_count: 0,
            last_used: None,
            created_at: now,
            updated_at: now,
        }
    }

    /// True when executing this snippet against `target_count` hosts requires explicit confirmation.
    pub fn requires_confirmation(&self, target_count: usize) -> bool {
        match self.risk {
            SnippetRisk::Destructive => true,
            SnippetRisk::Mutating => target_count > 1,
            SnippetRisk::Readonly => false,
        }
    }
}
