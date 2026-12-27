use super::*;

#[test]
fn redact_for_llm_scrubs_hypervisor_jwt_aws_and_private_keys() {
    let sample = concat!(
        "PVEAPIToken=root@pam!bssh=11111111-2222-3333-4444-555555555555\n",
        "vmware-api-session-id: abcdef0123456789deadbeef\n",
        "jwt=eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.signature1234\n",
        "aws=AKIAIOSFODNN7EXAMPLE\n",
        "db=postgres://admin:s3cr3tPass@db.internal:5432/prod\n",
        "cache=redis://:redisSecret@127.0.0.1:6379/0\n",
        "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjE=\n-----END OPENSSH PRIVATE KEY-----\n",
    );

    let first = redact_for_llm(sample, &[]);
    assert!(!first.text.contains("555555555555"));
    assert!(!first.text.contains("abcdef0123456789deadbeef"));
    assert!(!first.text.contains("signature1234"));
    assert!(!first.text.contains("AKIAIOSFODNN7EXAMPLE"));
    assert!(!first.text.contains("s3cr3tPass"));
    assert!(!first.text.contains("redisSecret"));
    assert!(!first.text.contains("b3BlbnNzaC1rZXktdjE="));
    assert!(first.total_redactions() >= 7);
    assert!(first.extra_redactions >= 2);

    // Idempotent second pass.
    let second = redact_for_llm(&first.text, &[]);
    assert_eq!(second.text, first.text);
    assert_eq!(second.total_redactions(), 0);
    assert_eq!(second.extra_redactions, 0);
}

#[test]
fn llm_backend_debug_never_exposes_key_material() {
    let backend = LlmBackend::OpenAiCompatible {
        endpoint: "https://api.example.com".into(),
        model: "gpt-4o-mini".into(),
        api_key_env: "OPENAI_API_KEY".into(),
    };
    let dbg = format!("{backend:?}");
    assert!(dbg.contains("OPENAI_API_KEY"));
    assert!(dbg.contains("<env-var-ref>"));
}

#[test]
fn synthesize_command_offline_maps_common_sre_intents_and_redacts_secrets() {
    let ports = synthesize_command_offline(
        &CommandSynthRequest {
            intent: "show listening tcp ports".into(),
            host_os: Some("linux".into()),
            cwd: None,
        },
        &[],
    );
    assert_eq!(ports.command, "ss -tulpn");
    assert!(!ports.used_llm);

    let with_secret = synthesize_command_offline(
        &CommandSynthRequest {
            intent: "check disk space using AKIAIOSFODNN7EXAMPLE".into(),
            host_os: None,
            cwd: None,
        },
        &[],
    );
    assert_eq!(with_secret.command, "df -hT");
    assert!(with_secret.redactions_applied >= 1);
}

#[test]
fn build_diagnosis_prompt_redacts_all_fields() {
    let req = ErrorDiagnosisRequest {
        command: "curl -H 'vmware-api-session-id: deadbeef12345678' https://vcenter".into(),
        exit_code: 22,
        cwd: Some("/srv/vault-secret-dir".into()),
        host_os: Some("Debian 12".into()),
        host_kind: Some("proxmox".into()),
        output_tail: "PVEAPIToken=root@pam!ci=aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee".into(),
    };
    let (prompt, count) = build_diagnosis_prompt(&req, &["vault-secret-dir".into()]);
    assert!(!prompt.contains("deadbeef12345678"));
    assert!(!prompt.contains("vault-secret-dir"));
    assert!(!prompt.contains("eeeeeeeeeeee"));
    assert!(count >= 3);
}

#[test]
fn offline_heuristics_classify_common_errors() {
    let cases = [
        (
            "cat /etc/shadow",
            1,
            "Permission denied",
            "Permission denied",
        ),
        (
            "nginx -g 'daemon off;'",
            1,
            "bind() failed (98: Address already in use)",
            "Port already in use",
        ),
        (
            "systemctl restart app",
            1,
            "Failed to start app.service",
            "systemd unit failed",
        ),
        ("apt upgrade", 100, "No space left on device", "Disk full"),
        (
            "curl https://bad.invalid",
            6,
            "Could not resolve host: bad.invalid",
            "DNS resolution failed",
        ),
        ("cargo build", 137, "Killed", "OOM killed"),
        (
            "curl http://127.0.0.1:8080",
            7,
            "Connection refused",
            "Connection refused",
        ),
        (
            "frobnicate",
            127,
            "bash: frobnicate: command not found",
            "Command not found",
        ),
    ];

    for (cmd, exit_code, output, expected_root) in cases {
        let req = ErrorDiagnosisRequest {
            command: cmd.into(),
            exit_code,
            cwd: None,
            host_os: Some("Linux".into()),
            host_kind: Some("ssh".into()),
            output_tail: output.into(),
        };
        let res = diagnose_offline_heuristics(&req, &[]);
        assert_eq!(res.root_cause, expected_root, "failed for output: {output}");
        assert!(res.suggested_fix.is_some());
    }
}

#[test]
fn parses_asciicast_v2_and_synthesizes_redacted_runbook() {
    let cast = concat!(
        r#"{"version":2,"width":120,"height":30,"timestamp":1700000000,"title":"Deploy API"}"#,
        "\n",
        r#"[0.1,"o","\u001b]7;file://web01/srv/app\u0007\u001b[32mops@web01:~$ \u001b[0m"]"#,
        "\n",
        r#"[0.5,"i","sudo systemctl restart api\r"]"#,
        "\n",
        r#"[1.0,"i","export DB_URL=postgres://app:topSecretPw@db:5432/app\r"]"#,
        "\n",
        r#"[1.2,"o","active\r\n"]"#,
        "\n",
    );

    let recording = parse_asciicast_v2(cast).unwrap();
    assert_eq!(recording.header.version, 2);
    assert_eq!(recording.header.width, 120);
    assert_eq!(recording.header.title.as_deref(), Some("Deploy API"));
    assert_eq!(recording.events.len(), 4);

    let runbook = synthesize_runbook_offline(&recording, &[]);
    assert!(runbook.markdown.contains("# Runbook: Deploy API"));
    assert!(runbook.markdown.contains("## Prerequisites"));
    assert!(runbook.markdown.contains("## Step-by-Step Commands"));
    assert!(runbook.markdown.contains("## Verification"));
    assert!(!runbook.markdown.contains("topSecretPw"));
    assert!(runbook.redactions_applied >= 1);
    assert_eq!(runbook.snippets.len(), 2);
    assert_eq!(runbook.snippets[0].risk, "medium");
    assert!(
        runbook.snippets[0]
            .command
            .contains("systemctl restart api")
    );
}

#[test]
fn parse_asciicast_rejects_invalid_version() {
    let bad = r#"{"version":1,"width":80,"height":24}"#;
    assert!(parse_asciicast_v2(bad).is_err());
}

#[test]
fn strip_ansi_removes_csi_and_osc_sequences() {
    let input = "\x1b]7;file://h/tmp\x07\x1b[1;31merror\x1b[0m: boom\r\n\x1b]133;D;1\x1b\\";
    assert_eq!(strip_ansi_escapes(input), "error: boom\n");
}
