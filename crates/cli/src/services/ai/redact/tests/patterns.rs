use super::*;

#[test]
fn url_credentials_keep_scheme_user_and_host() {
    let text = "postgres://app_user:s3cr3t-P4ss@db.internal:5432/app";
    let (out, redactions) = redact(text);
    assert_eq!(
        out,
        "postgres://app_user:«redacted:url-credentials»@db.internal:5432/app"
    );
    assert_eq!(kinds(&redactions), vec![("url-credentials", 1)]);
}

#[test]
fn url_without_credentials_untouched() {
    assert_untouched("https://example.com:8443/healthz");
}

#[test]
fn url_credentials_are_idempotent() {
    let text = "ssh://deploy:Vh8kQ2mN4p@host.example";
    let (first, _) = redact(text);
    let (second, redactions) = redact(&first);
    assert_eq!(second, first);
    assert!(redactions.is_empty());
}

// ------------------------------------------------------------ key=value

#[test]
fn yaml_password_detected() {
    let text = format!("password: {}", fake_value());
    let (out, redactions) = redact(&text);
    assert_eq!(out, format!("password: {}", marker("password")));
    assert_eq!(kinds(&redactions), vec![("password", 1)]);
}

#[test]
fn json_password_keeps_quotes() {
    let text = format!("{{\"password\": \"{}\"}}", fake_value());
    let (out, redactions) = redact(&text);
    assert_eq!(out, format!("{{\"password\": \"{}\"}}", marker("password")));
    assert_eq!(kinds(&redactions), vec![("password", 1)]);
}

#[test]
fn cli_password_flag_detected() {
    let text = format!("--password={}", fake_value());
    let (out, redactions) = redact(&text);
    assert_eq!(out, format!("--password={}", marker("password")));
    assert_eq!(kinds(&redactions), vec![("password", 1)]);
}

#[test]
fn db_password_env_var_detected() {
    let text = format!("DB_PASSWORD={}", fake_value());
    let (out, redactions) = redact(&text);
    assert_eq!(out, format!("DB_PASSWORD={}", marker("password")));
    assert_eq!(kinds(&redactions), vec![("password", 1)]);
}

#[test]
fn client_secret_detected_as_secret() {
    let text = format!("client_secret = \"{}\"", fake_value());
    let (out, redactions) = redact(&text);
    assert_eq!(out, format!("client_secret = \"{}\"", marker("secret")));
    assert_eq!(kinds(&redactions), vec![("secret", 1)]);
}

#[test]
fn uppercase_secret_key_detected() {
    let text = format!("SECRET_KEY={}", fake_value());
    assert_redacted(&text, "secret");
}

#[test]
fn api_key_with_high_entropy_detected_as_secret() {
    let text = format!("api_key = {}", fake_value());
    assert_redacted(&text, "secret");
}

#[test]
fn api_key_with_low_entropy_ignored() {
    assert_untouched("api_key = abc123");
}

#[test]
fn placeholder_password_values_ignored() {
    for text in [
        "password: changeme",
        "password: null",
        "password: ***",
        "password: <your-password>",
        "password: your_password",
    ] {
        assert_untouched(text);
    }
}

#[test]
fn variable_reference_password_value_ignored() {
    assert_untouched("password: ${DB_PASSWORD}");
    assert_untouched("password: $DB_PASSWORD");
}

#[test]
fn short_password_value_ignored() {
    assert_untouched(&format!("{}: abc12", "password"));
}

#[test]
fn dash_p_flag_is_not_a_password_key() {
    assert_untouched("-p Vh8kQ2mN4p");
}

#[test]
fn tokenizer_is_not_a_token_key() {
    assert_untouched("tokenizer: standard");
}

#[test]
fn myauthenticator_is_not_an_auth_key() {
    assert_untouched("myauthenticator = Vh8kQ2mN4p");
}

#[test]
fn key_value_is_idempotent() {
    let text = format!("password={} client_secret={}", fake_value(), fake_value());
    let (first, _) = redact(&text);
    let (second, redactions) = redact(&first);
    assert_eq!(second, first);
    assert!(redactions.is_empty(), "{redactions:?}");
}

// ------------------------------------------------------------ .env lines

#[test]
fn env_line_with_high_entropy_value_detected() {
    let value = "9fK2mQ7xL4vN8pR1sT6wY3zB5cD0eH7j";
    let text = format!("DEPLOY_RUN_ID={value}");
    let (out, redactions) = redact(&text);
    assert_eq!(out, format!("DEPLOY_RUN_ID={}", marker("env-secret")));
    assert_eq!(kinds(&redactions), vec![("env-secret", 1)]);
}

#[test]
fn env_line_with_short_value_ignored() {
    assert_untouched("DEPLOY_NAME=staging-eu-west");
}

// ------------------------------------------------------------ vault

#[test]
fn vault_secret_replaced() {
    let secret = "correct-horse-battery-staple";
    let redactor = with_vault(&[secret]);
    let (out, redactions) = redactor.redact(&format!("password was {secret} here"));
    assert_eq!(out, format!("password was {} here", marker("vault-secret")));
    assert_eq!(kinds(&redactions), vec![("vault-secret", 1)]);
}

#[test]
fn vault_secret_trimmed_before_matching() {
    let redactor = with_vault(&["  another-long-secret  "]);
    let (out, redactions) = redactor.redact("another-long-secret");
    assert_eq!(out, marker("vault-secret"));
    assert_eq!(kinds(&redactions), vec![("vault-secret", 1)]);
}

#[test]
fn short_vault_secret_ignored() {
    let redactor = with_vault(&["abcde"]);
    let (out, redactions) = redactor.redact("abcde");
    assert_eq!(out, "abcde");
    assert!(redactions.is_empty());
}

#[test]
fn multiline_vault_secret_replaced() {
    let secret = "line-one\nline-two\nline-three";
    let redactor = with_vault(&[secret]);
    let (out, redactions) = redactor.redact(&format!("start\n{secret}\nend"));
    assert_eq!(out, format!("start\n{}\nend", marker("vault-secret")));
    assert_eq!(kinds(&redactions), vec![("vault-secret", 1)]);
}

#[test]
fn vault_secrets_can_be_disabled() {
    let rules = RedactRules {
        vault_secrets: false,
        patterns: "default".to_string(),
    };
    let redactor = SecretRedactor::new(vec!["correct-horse-battery".to_string()], &rules);
    let (out, redactions) = redactor.redact("correct-horse-battery");
    assert_eq!(out, "correct-horse-battery");
    assert!(redactions.is_empty());
}

#[test]
fn patterns_off_leaves_only_vault_secrets() {
    let rules = RedactRules {
        vault_secrets: true,
        patterns: "off".to_string(),
    };
    let redactor = SecretRedactor::new(vec!["correct-horse-battery".to_string()], &rules);
    let text = format!("correct-horse-battery {}", fake_aws_key());
    let (out, redactions) = redactor.redact(&text);
    assert_eq!(
        out,
        format!("{} {}", marker("vault-secret"), fake_aws_key())
    );
    assert_eq!(kinds(&redactions), vec![("vault-secret", 1)]);
}

#[test]
fn unknown_patterns_value_behaves_as_default() {
    let rules = RedactRules {
        vault_secrets: true,
        patterns: "custom".to_string(),
    };
    let redactor = SecretRedactor::new(Vec::new(), &rules);
    let (out, redactions) = redactor.redact(&fake_aws_key());
    assert_eq!(out, marker("aws-key"));
    assert_eq!(kinds(&redactions), vec![("aws-key", 1)]);
}

#[test]
fn overlapping_vault_secrets_longest_first() {
    let redactor = with_vault(&["abcdef", "abcdef123456"]);
    let (out, redactions) = redactor.redact("abcdef123456 and abcdef");
    assert_eq!(
        out,
        format!("{} and {}", marker("vault-secret"), marker("vault-secret"))
    );
    assert_eq!(kinds(&redactions), vec![("vault-secret", 2)]);
}

// ------------------------------------------------------------ bookkeeping

#[test]
fn counts_are_summed_per_kind() {
    let text = format!("{} {}", fake_aws_key(), fake_aws_key());
    let (out, redactions) = redact(&text);
    assert_eq!(out, format!("{} {}", marker("aws-key"), marker("aws-key")));
    assert_eq!(kinds(&redactions), vec![("aws-key", 2)]);
}

#[test]
fn multiple_secrets_on_one_line() {
    let text = format!(
        "aws={} github={} password={}",
        fake_aws_key(),
        fake_github_token(),
        fake_value()
    );
    let (out, redactions) = redact(&text);
    assert_eq!(
        out,
        format!(
            "aws={} github={} password={}",
            marker("aws-key"),
            marker("github-token"),
            marker("password")
        )
    );
    assert_eq!(
        kinds(&redactions),
        vec![("aws-key", 1), ("github-token", 1), ("password", 1)]
    );
}

#[test]
fn redactions_are_sorted_by_kind() {
    let text = format!(
        "password={} stripe={} aws={}",
        fake_value(),
        fake_stripe_key(),
        fake_aws_key()
    );
    let (_, redactions) = redact(&text);
    assert_eq!(
        kinds(&redactions),
        vec![("aws-key", 1), ("password", 1), ("stripe-key", 1)]
    );
}

#[test]
fn redaction_is_idempotent() {
    let text = format!(
        "key {} jwt {} url postgres://u:Vh8kQ2mN4p@h/db password={}",
        fake_aws_key(),
        fake_jwt(),
        fake_value()
    );
    let (first, redactions) = redact(&text);
    assert!(!redactions.is_empty());
    let (second, again) = redact(&first);
    assert_eq!(second, first);
    assert!(again.is_empty(), "{again:?}");
}

#[test]
fn non_secrets_are_untouched() {
    let cases = [
        "commit 9fceb02d0ae598e95dc970b74767f19372d61af8",
        "job 550e8400-e29b-41d4-a716-446655440000 finished",
        "sshd[123]: Accepted publickey for deploy from 10.0.0.5 port 51234",
        "GET /healthz 200 in 3ms",
        "Bearer",
        "tokenizer",
    ];
    for text in cases {
        assert_untouched(text);
    }
}

#[test]
fn unicode_text_does_not_panic_and_is_preserved() {
    let text = format!("café: naïve — {} — ключ", fake_aws_key());
    let (out, redactions) = redact(&text);
    assert_eq!(out, format!("café: naïve — {} — ключ", marker("aws-key")));
    assert_eq!(kinds(&redactions), vec![("aws-key", 1)]);
}

#[test]
fn multibyte_text_around_markers_is_preserved() {
    let text = format!("ünïcodé {} password={}; 尾", fake_value(), fake_value());
    let (out, redactions) = redact(&text);
    assert!(out.starts_with("ünïcodé "));
    assert!(out.ends_with("; 尾"));
    assert!(out.contains(&marker("password")));
    assert_eq!(kinds(&redactions), vec![("password", 1)]);
}

#[test]
fn empty_input_is_unchanged() {
    let (out, redactions) = redact("");
    assert!(out.is_empty());
    assert!(redactions.is_empty());
}

#[test]
fn large_mixed_input_is_fast() {
    let line = "2026-10-24T12:00:00Z host sshd[42]: session opened for deploy\n\
                job 550e8400-e29b-41d4-a716-446655440000 done in 12ms\n\
                curl -sS https://example.com/healthz -> 200\n";
    let mut corpus = String::with_capacity(300 * 1024);
    while corpus.len() < 256 * 1024 {
        corpus.push_str(line);
        corpus.push_str(&format!("export KEY={}\n", fake_aws_key()));
        corpus.push_str(&format!("password: {}\n", fake_value()));
    }

    let started = Instant::now();
    let (out, redactions) = redact(&corpus);
    let elapsed = started.elapsed();

    assert!(
        elapsed < Duration::from_secs(3),
        "redacting 256 KiB took {elapsed:?}"
    );
    assert!(out.contains(&marker("aws-key")));
    assert!(out.contains(&marker("password")));
    assert!(redactions.iter().any(|r| r.kind == "aws-key"));
}
