//! The compiled regexes, built once.

use std::sync::LazyLock;

use regex::{Regex, RegexSet};
use tracing::warn;

/// Regexes compiled once per process.
///
/// Building cannot fail for these literals (a test checks every rule), but a
/// failure disables only that rule and is logged without the pattern text.
pub(super) static PATTERNS: LazyLock<Patterns> = LazyLock::new(Patterns::build);

pub(super) const IDX_AWS_KEY: usize = 0;
pub(super) const IDX_AWS_SECRET: usize = 1;
pub(super) const IDX_GITHUB_TOKEN: usize = 2;
pub(super) const IDX_GITLAB_TOKEN: usize = 3;
pub(super) const IDX_SLACK_TOKEN: usize = 4;
pub(super) const IDX_STRIPE_KEY: usize = 5;
pub(super) const IDX_JWT: usize = 6;
pub(super) const IDX_BEARER: usize = 7;
pub(super) const IDX_URL_CREDENTIALS: usize = 8;
pub(super) const IDX_KEY_VALUE: usize = 9;
pub(super) const IDX_ENV_LINE: usize = 10;

pub(super) struct Patterns {
    pub(super) private_key: Option<Regex>,
    pub(super) private_key_truncated: Option<Regex>,
    pub(super) aws_key: Option<Regex>,
    pub(super) aws_secret: Option<Regex>,
    pub(super) github_token: Option<Regex>,
    pub(super) gitlab_token: Option<Regex>,
    pub(super) slack_token: Option<Regex>,
    pub(super) stripe_key: Option<Regex>,
    pub(super) jwt: Option<Regex>,
    pub(super) bearer: Option<Regex>,
    pub(super) url_credentials: Option<Regex>,
    pub(super) key_value: Option<Regex>,
    pub(super) env_line: Option<Regex>,
    /// Single-pass DFA prefilter over the post-vault patterns (`IDX_*`) so
    /// non-matching text skips individual regex passes.
    pub(super) post_vault_set: Option<RegexSet>,
}

impl Patterns {
    fn build() -> Self {
        const AWS_KEY: &str = r"\b(?:AKIA|ASIA|AGPA|AIDA|AROA|ANPA|ANVA|AIPA)[A-Z0-9]{16}\b";
        const AWS_SECRET: &str = r#"(?i)(?P<pre>aws[_-]?secret[_-]?access[_-]?key\s*["']?\s*[:=]\s*)(?P<q>["']?)(?P<value>[A-Za-z0-9/+=]{40})(?P<postv>["']?)"#;
        const GITHUB_TOKEN: &str = r"\b(?:gh[pousr]_[A-Za-z0-9]{36,}|github_pat_[A-Za-z0-9_]{22,})";
        const GITLAB_TOKEN: &str = r"\bglpat-[A-Za-z0-9_-]{20,}";
        const SLACK_TOKEN: &str = r"\bxox[abprs]-[A-Za-z0-9-]{10,}";
        const STRIPE_KEY: &str = r"\b(?:sk|rk)_(?:live|test)_[A-Za-z0-9]{16,}";
        const JWT: &str = r"\beyJ[A-Za-z0-9_-]{4,}\.eyJ[A-Za-z0-9_-]{4,}\.[A-Za-z0-9_-]{4,}";
        const BEARER: &str = r"(?i)(?P<pre>\bbearer\s+)(?P<value>[A-Za-z0-9._~+/=-]{20,})";
        const URL_CREDENTIALS: &str = r"\b(?P<scheme>[A-Za-z][A-Za-z0-9+.-]{1,15})://(?P<user>[^\s:/@]{1,64}):(?P<pass>[^\s@/]{1,256})@";
        const KEY_VALUE: &str = r#"(?i)(?P<key>(?:[A-Za-z0-9-]*[_.-])?(?:password|passwd|pwd|secret|token|api[_-]?key|access[_-]?key|auth|credentials?|private[_-]?key)(?:[_.-][A-Za-z0-9]+)*)(?P<postq>["']?)(?P<sep>\s*[:=]\s*)(?P<q>["']?)(?P<value>[^\s"'`,;#<>()\[\]{}]+)(?P<postv>["']?)"#;
        const ENV_LINE: &str = r#"(?m)^(?P<key>[A-Za-z_][A-Za-z0-9_]*)=(?P<q>["']?)(?P<value>[^\s"'#<>]+)(?P<postv>["']?)\r?$"#;

        let post_vault_set = RegexSet::new([
            AWS_KEY,
            AWS_SECRET,
            GITHUB_TOKEN,
            GITLAB_TOKEN,
            SLACK_TOKEN,
            STRIPE_KEY,
            JWT,
            BEARER,
            URL_CREDENTIALS,
            KEY_VALUE,
            ENV_LINE,
        ])
        .ok();

        Self {
            // RSA, EC, DSA, OPENSSH, ENCRYPTED, PKCS#8 and PGP blocks.
            private_key: compile(
                "private-key",
                r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY[A-Z0-9 ]*-----.*?-----END [A-Z0-9 ]*PRIVATE KEY[A-Z0-9 ]*-----",
            ),
            private_key_truncated: compile(
                "private-key",
                r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY[A-Z0-9 ]*-----.*$",
            ),
            aws_key: compile("aws-key", AWS_KEY),
            aws_secret: compile("aws-secret", AWS_SECRET),
            github_token: compile("github-token", GITHUB_TOKEN),
            gitlab_token: compile("gitlab-token", GITLAB_TOKEN),
            slack_token: compile("slack-token", SLACK_TOKEN),
            stripe_key: compile("stripe-key", STRIPE_KEY),
            jwt: compile("jwt", JWT),
            bearer: compile("bearer", BEARER),
            url_credentials: compile("url-credentials", URL_CREDENTIALS),
            key_value: compile("key-value", KEY_VALUE),
            env_line: compile("env-secret", ENV_LINE),
            post_vault_set,
        }
    }
}

fn compile(rule: &str, pattern: &str) -> Option<Regex> {
    match Regex::new(pattern) {
        Ok(regex) => Some(regex),
        Err(_) => {
            // Never log the pattern or the input: only the rule name.
            warn!(rule, "redaction pattern failed to compile; rule disabled");
            None
        }
    }
}
