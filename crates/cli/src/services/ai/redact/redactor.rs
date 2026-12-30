//! `SecretRedactor`: applies the rules in their fixed order.

use std::borrow::Cow;
use std::collections::BTreeMap;

use crate::services::ai::types::{RedactRules, Redaction, Redactor};

use super::patterns::{
    IDX_AWS_KEY, IDX_AWS_SECRET, IDX_BEARER, IDX_ENV_LINE, IDX_GITHUB_TOKEN, IDX_GITLAB_TOKEN,
    IDX_JWT, IDX_KEY_VALUE, IDX_SLACK_TOKEN, IDX_STRIPE_KEY, IDX_URL_CREDENTIALS, PATTERNS,
};
use super::rules::{
    apply_aws_secret, apply_bearer, apply_env_secrets, apply_key_value, apply_pattern,
    apply_url_credentials, marker,
};

pub(super) const MARKER_OPEN: &str = "«redacted:";
pub(super) const MARKER_CLOSE: &str = "»";

/// Kind counts, sorted by kind. All kinds are static strings.
pub(super) type Counts = BTreeMap<&'static str, usize>;

/// Exact values from the vault plus the pattern rules that are active.
pub struct SecretRedactor {
    vault_secrets: Vec<String>,
    rules: RedactRules,
}

impl SecretRedactor {
    /// `vault_secrets`: exact values to remove (passwords, tokens from the bssh vault).
    /// Values shorter than six characters are too likely to match ordinary text
    /// and are skipped; remaining values are sorted longest-first and deduplicated
    /// once so `redact()` never repeats that work.
    pub fn new(vault_secrets: Vec<String>, rules: &RedactRules) -> Self {
        let mut prepared: Vec<String> = vault_secrets
            .into_iter()
            .map(|secret| secret.trim().to_string())
            .filter(|secret| secret.chars().count() >= 6 && !secret.contains(MARKER_OPEN))
            .collect();
        // Longest first by bytes: a value that contains another is always longer.
        prepared.sort_unstable_by(|a, b| b.len().cmp(&a.len()).then_with(|| b.cmp(a)));
        prepared.dedup();
        Self {
            vault_secrets: prepared,
            rules: rules.clone(),
        }
    }

    /// Replace exact vault values, longest first so a value that contains a
    /// shorter one is removed whole.
    fn redact_vault<'a>(&self, text: Cow<'a, str>, counts: &mut Counts) -> Cow<'a, str> {
        let mut out = text;
        let mut replacement: Option<String> = None;
        for secret in &self.vault_secrets {
            let mut iter = out.match_indices(secret.as_str()).peekable();
            if iter.peek().is_none() {
                continue;
            }
            let rep = replacement.get_or_insert_with(|| marker("vault-secret"));
            let mut replaced = String::with_capacity(out.len());
            let mut last = 0usize;
            let mut hits = 0usize;
            for (idx, matched) in iter {
                replaced.push_str(&out[last..idx]);
                replaced.push_str(rep);
                last = idx + matched.len();
                hits += 1;
            }
            replaced.push_str(&out[last..]);
            out = Cow::Owned(replaced);
            *counts.entry("vault-secret").or_insert(0) += hits;
        }
        out
    }
}

impl Redactor for SecretRedactor {
    fn redact(&self, text: &str) -> (String, Vec<Redaction>) {
        let patterns = &*PATTERNS;
        let enabled = self.rules.patterns != "off";
        let mut counts = Counts::new();
        let mut out = Cow::Borrowed(text);

        if enabled && out.contains("-----BEGIN ") {
            // Whole blocks first: their bodies must not be picked apart by the
            // token rules. A block with no END line is dropped to the end.
            out = apply_pattern(
                patterns.private_key.as_ref(),
                "private-key",
                out,
                &mut counts,
            );
            if out.contains("-----BEGIN ") {
                out = apply_pattern(
                    patterns.private_key_truncated.as_ref(),
                    "private-key",
                    out,
                    &mut counts,
                );
            }
        }
        if self.rules.vault_secrets && !self.vault_secrets.is_empty() {
            out = self.redact_vault(out, &mut counts);
        }
        if enabled && !out.is_empty() {
            let matched = patterns
                .post_vault_set
                .as_ref()
                .map(|set| set.matches(&out));
            let hit = |idx: usize| matched.as_ref().is_none_or(|m| m.matched(idx));

            if hit(IDX_AWS_KEY) {
                out = apply_pattern(patterns.aws_key.as_ref(), "aws-key", out, &mut counts);
            }
            if hit(IDX_AWS_SECRET) {
                out = apply_aws_secret(patterns.aws_secret.as_ref(), out, &mut counts);
            }
            if hit(IDX_GITHUB_TOKEN) {
                out = apply_pattern(
                    patterns.github_token.as_ref(),
                    "github-token",
                    out,
                    &mut counts,
                );
            }
            if hit(IDX_GITLAB_TOKEN) {
                out = apply_pattern(
                    patterns.gitlab_token.as_ref(),
                    "gitlab-token",
                    out,
                    &mut counts,
                );
            }
            if hit(IDX_SLACK_TOKEN) {
                out = apply_pattern(
                    patterns.slack_token.as_ref(),
                    "slack-token",
                    out,
                    &mut counts,
                );
            }
            if hit(IDX_STRIPE_KEY) {
                out = apply_pattern(patterns.stripe_key.as_ref(), "stripe-key", out, &mut counts);
            }
            if hit(IDX_JWT) {
                out = apply_pattern(patterns.jwt.as_ref(), "jwt", out, &mut counts);
            }
            if hit(IDX_BEARER) {
                out = apply_bearer(patterns.bearer.as_ref(), out, &mut counts);
            }
            if hit(IDX_URL_CREDENTIALS) {
                out = apply_url_credentials(patterns.url_credentials.as_ref(), out, &mut counts);
            }
            if hit(IDX_KEY_VALUE) {
                out = apply_key_value(patterns.key_value.as_ref(), out, &mut counts);
            }
            if hit(IDX_ENV_LINE) {
                out = apply_env_secrets(patterns.env_line.as_ref(), out, &mut counts);
            }
        }

        let redactions = counts
            .into_iter()
            .map(|(kind, count)| Redaction {
                kind: kind.to_string(),
                count,
            })
            .collect();
        (out.into_owned(), redactions)
    }
}
