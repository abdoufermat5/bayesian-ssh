use super::patterns::PATTERNS;
use super::rules::marker;
use super::*;

use crate::services::ai::types::{RedactRules, Redaction, Redactor};
use std::time::{Duration, Instant};

// Synthetic values only: built here, never real credentials.

fn fake_aws_key() -> String {
    format!("AKIA{}", "IOSFODNN7EXAMPLE")
}

fn fake_aws_secret() -> String {
    "Ab1/".repeat(10)
}

fn fake_github_token() -> String {
    format!("ghp_{}", "Ab1".repeat(12))
}

fn fake_github_pat() -> String {
    format!("github_pat_{}", "A1b2C3d4E5".repeat(3))
}

fn fake_gitlab_token() -> String {
    format!("glpat-{}", "Ab1_xy".repeat(4))
}

fn fake_slack_token() -> String {
    // Assembled at run time so secret scanners do not flag the fixture.
    format!("xoxb-{}-{}", "1234".repeat(3), "abcd".repeat(6))
}

fn fake_stripe_key() -> String {
    format!("sk_live_{}", "Ab1".repeat(8))
}

fn fake_jwt() -> &'static str {
    "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.\
     eyJzdWIiOiIxMjM0NTY3ODkwIn0.\
     dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U"
}

fn fake_bearer() -> String {
    "Zx9-._~+/AbCdEfGhIjKlMnOpQrStUvWx".to_string()
}

fn fake_value() -> &'static str {
    "Vh8kQ2mN4pQ7"
}

fn default_redactor() -> SecretRedactor {
    SecretRedactor::new(Vec::new(), &RedactRules::default())
}

fn redact(text: &str) -> (String, Vec<Redaction>) {
    default_redactor().redact(text)
}

fn with_vault(secrets: &[&str]) -> SecretRedactor {
    SecretRedactor::new(
        secrets.iter().map(|s| (*s).to_string()).collect(),
        &RedactRules::default(),
    )
}

fn kinds(redactions: &[Redaction]) -> Vec<(&str, usize)> {
    redactions
        .iter()
        .map(|r| (r.kind.as_str(), r.count))
        .collect()
}

fn assert_redacted(text: &str, kind: &str) {
    let (out, redactions) = redact(text);
    let expected = marker(kind);
    assert!(
        out.contains(&expected),
        "expected {expected:?} in {out:?} for input {text:?}"
    );
    assert_eq!(kinds(&redactions), vec![(kind, 1)], "input {text:?}");
}

fn assert_untouched(text: &str) {
    let (out, redactions) = redact(text);
    assert_eq!(out, text, "input {text:?}");
    assert!(redactions.is_empty(), "input {text:?}: {redactions:?}");
}

// ------------------------------------------------------------ patterns

#[test]
fn every_pattern_compiles() {
    let p = &*PATTERNS;
    let rules = [
        ("private-key", p.private_key.is_some()),
        ("private-key-truncated", p.private_key_truncated.is_some()),
        ("aws-key", p.aws_key.is_some()),
        ("aws-secret", p.aws_secret.is_some()),
        ("github-token", p.github_token.is_some()),
        ("gitlab-token", p.gitlab_token.is_some()),
        ("slack-token", p.slack_token.is_some()),
        ("stripe-key", p.stripe_key.is_some()),
        ("jwt", p.jwt.is_some()),
        ("bearer", p.bearer.is_some()),
        ("url-credentials", p.url_credentials.is_some()),
        ("key-value", p.key_value.is_some()),
        ("env-secret", p.env_line.is_some()),
    ];
    for (rule, present) in rules {
        assert!(present, "rule {rule} did not compile");
    }
}

// ------------------------------------------------------------ aws

#[test]
fn aws_access_key_detected() {
    let text = format!("export KEY={}", fake_aws_key());
    assert_redacted(&text, "aws-key");
}

#[test]
fn aws_access_key_inside_a_word_is_not_matched() {
    assert_untouched(&format!("x{}", fake_aws_key()));
}

#[test]
fn aws_secret_access_key_value_detected() {
    let text = format!("aws_secret_access_key = {}", fake_aws_secret());
    let (out, redactions) = redact(&text);
    assert_eq!(
        out,
        format!("aws_secret_access_key = {}", marker("aws-secret"))
    );
    assert_eq!(kinds(&redactions), vec![("aws-secret", 1)]);
}

// ------------------------------------------------------------ private keys

fn pem_block(label: &str, body: &str) -> String {
    format!("-----BEGIN {label}-----\n{body}\n-----END {label}-----")
}

#[test]
fn rsa_private_key_block_replaced_whole() {
    let body = "MIIEowIBAAKCAQEAxFq7b1n0FAKEkeyFAKEkey0123456789abcdefghijklm";
    let pem = pem_block("RSA PRIVATE KEY", body);
    let (out, redactions) = redact(&format!("before\n{pem}\nafter"));
    assert_eq!(out, format!("before\n{}\nafter", marker("private-key")));
    assert!(!out.contains(body));
    assert_eq!(kinds(&redactions), vec![("private-key", 1)]);
}

#[test]
fn ec_private_key_block_detected() {
    let pem = pem_block("EC PRIVATE KEY", "MHcCAQEEIFakeECFakeECFakeECFakeECFakeEC");
    assert_redacted(&pem, "private-key");
}

#[test]
fn openssh_private_key_block_detected() {
    let pem = pem_block(
        "OPENSSH PRIVATE KEY",
        "b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQ",
    );
    assert_redacted(&pem, "private-key");
}

#[test]
fn encrypted_private_key_block_detected() {
    let pem = pem_block("ENCRYPTED PRIVATE KEY", &"MIIE".repeat(16));
    assert_redacted(&pem, "private-key");
}

#[test]
fn pgp_private_key_block_detected() {
    let pem = pem_block("PGP PRIVATE KEY BLOCK", "lQOYBFakeFakeFakeFakeFakeFakeFake");
    assert_redacted(&pem, "private-key");
}

#[test]
fn truncated_private_key_block_redacts_to_the_end() {
    let text = "prefix\n-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAABG5vbmU";
    let (out, redactions) = redact(text);
    assert_eq!(out, format!("prefix\n{}", marker("private-key")));
    assert_eq!(kinds(&redactions), vec![("private-key", 1)]);
}

// ------------------------------------------------------------ tokens

#[test]
fn github_classic_token_detected() {
    assert_redacted(&format!("token: {}", fake_github_token()), "github-token");
}

#[test]
fn github_fine_grained_token_detected() {
    assert_redacted(&format!("token: {}", fake_github_pat()), "github-token");
}

#[test]
fn short_github_token_ignored() {
    assert_untouched("ghp_shorttoken");
}

#[test]
fn gitlab_token_detected() {
    assert_redacted(&format!("TOKEN={}", fake_gitlab_token()), "gitlab-token");
}

#[test]
fn short_gitlab_token_ignored() {
    assert_untouched("glpat-tooshort");
}

#[test]
fn slack_token_detected() {
    assert_redacted(&format!("SLACK={}", fake_slack_token()), "slack-token");
}

#[test]
fn stripe_key_detected() {
    assert_redacted(&format!("STRIPE={}", fake_stripe_key()), "stripe-key");
}

#[test]
fn jwt_detected() {
    assert_redacted(&format!("authorization payload {}", fake_jwt()), "jwt");
}

#[test]
fn bearer_token_keeps_the_header_prefix() {
    let text = format!("Authorization: Bearer {}", fake_bearer());
    let (out, redactions) = redact(&text);
    assert_eq!(out, format!("Authorization: Bearer {}", marker("bearer")));
    assert_eq!(kinds(&redactions), vec![("bearer", 1)]);
}

#[test]
fn bare_bearer_token_detected() {
    assert_redacted(&format!("sent Bearer {}", fake_bearer()), "bearer");
}

#[test]
fn short_bearer_value_ignored() {
    assert_untouched("Authorization: Bearer short");
}

#[test]
fn basic_auth_is_left_alone() {
    // Decision: only the Bearer scheme is redacted. Basic credentials are a
    // blob bssh cannot tell apart from other base64, and vault values cover
    // the exact secrets; the design names Bearer only (section 8).
    assert_untouched("Authorization: Basic dXNlcjpwYXNz");
}

#[test]
fn regex_set_prefilter_matches_every_rule_and_skips_clean_text() {
    let set = super::patterns::PATTERNS
        .post_vault_set
        .as_ref()
        .expect("post_vault_set compiles");
    assert!(
        !set.is_match("normal ssh output: up 42 days, load average: 0.12, 0.08, 0.04"),
        "clean text should not trigger any post-vault regex"
    );

    let samples = [
        (format!("key={}", fake_aws_key()), "aws-key"),
        (
            format!("aws_secret_access_key={}", fake_aws_secret()),
            "aws-secret",
        ),
        (format!("gh={}", fake_github_token()), "github-token"),
        (format!("gl={}", fake_gitlab_token()), "gitlab-token"),
        (format!("sl={}", fake_slack_token()), "slack-token"),
        (format!("st={}", fake_stripe_key()), "stripe-key"),
        (format!("jwt={}", fake_jwt()), "jwt"),
        (format!("Bearer {}", fake_bearer()), "bearer"),
        (
            "postgres://admin:S3cr3tPass!99@db.internal:5432/app".to_string(),
            "url-credentials",
        ),
        ("db_password=SuperSecretValue99!".to_string(), "password"),
    ];
    for (sample, expected_kind) in samples {
        assert!(
            set.is_match(&sample),
            "prefilter missed sample for {expected_kind}"
        );
        let (redacted, findings) = redact(&sample);
        assert!(
            redacted.contains(&marker(expected_kind)),
            "expected {expected_kind} marker in {redacted}"
        );
        assert!(
            findings.iter().any(|r| r.kind == expected_kind),
            "expected finding {expected_kind} in {findings:?}"
        );
    }

    // Single-pass vault replacement handles repeated occurrences cleanly.
    let vault_redactor = SecretRedactor::new(
        vec!["TopSecretToken123".to_string()],
        &RedactRules {
            vault_secrets: true,
            patterns: "default".into(),
        },
    );
    let (out, findings) = vault_redactor.redact("a=TopSecretToken123 b=TopSecretToken123");
    assert_eq!(
        out,
        format!("a={} b={}", marker("vault-secret"), marker("vault-secret"))
    );
    assert_eq!(kinds(&findings), vec![("vault-secret", 2)]);
}

// ------------------------------------------------------------ urls

mod patterns;
