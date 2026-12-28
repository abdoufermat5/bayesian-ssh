use super::*;

// ── Email verification on account creation ──────────────────────────────

use crate::services::teams::client::mock::mock_server;
use bssh_teams_proto::api::CreateAccountResponse;

/// Answers `read_code` from a script and records the notices it was shown.
struct ScriptedPrompt {
    terminal: bool,
    answers: std::collections::VecDeque<Option<&'static str>>,
    notices: Vec<String>,
}

impl ScriptedPrompt {
    fn new(terminal: bool, answers: &[Option<&'static str>]) -> Self {
        Self {
            terminal,
            answers: answers.iter().copied().collect(),
            notices: Vec::new(),
        }
    }
}

impl EmailCodePrompt for ScriptedPrompt {
    fn terminal(&self) -> bool {
        self.terminal
    }

    fn read_code(&mut self, notice: Option<&str>) -> Result<Option<String>> {
        if let Some(notice) = notice {
            self.notices.push(notice.to_string());
        }
        Ok(self
            .answers
            .pop_front()
            .expect("the code was asked for more often than scripted")
            .map(str::to_string))
    }
}

fn local_store(dir: &tempfile::TempDir) -> TeamsStore {
    TeamsStore::open(&AppConfig {
        database_path: dir.path().join("bssh.db"),
        ..Default::default()
    })
    .unwrap()
}

fn verification_required() -> String {
    r#"{"code":"email_verification_required","message":"verify your email first"}"#.to_string()
}

fn invalid_code() -> String {
    r#"{"code":"invalid_email_code","message":"that code is wrong or expired"}"#.to_string()
}

fn code_sent(expires_in_secs: u64) -> String {
    serde_json::to_string(&EmailCodeResponse { expires_in_secs }).unwrap()
}

fn account_created() -> String {
    serde_json::to_string(&CreateAccountResponse {
        account_id: Uuid::from_u128(5),
        device_id: Uuid::from_u128(6),
    })
    .unwrap()
}

#[tokio::test]
async fn init_mails_a_code_and_retries_with_it() {
    let (url, seen) = mock_server(|i| match i {
        0 => (403, verification_required()),
        1 => (200, code_sent(900)),
        _ => (200, account_created()),
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let store = local_store(&dir);
    let mut prompt = ScriptedPrompt::new(true, &[Some("123456")]);

    let identity = init_interactive(
        &store,
        &InitParams {
            server_url: &url,
            email: "Ana@Example.com",
            device_name: "laptop",
            passphrase: "a long passphrase",
            invite_token: None,
            email_code: None,
        },
        &mut prompt,
    )
    .await
    .unwrap();

    assert_eq!(identity.email, "ana@example.com");
    assert_eq!(identity.account_id, Uuid::from_u128(5));
    assert!(load_identity(store.database()).unwrap().is_some());
    assert_eq!(
        prompt.notices,
        ["A verification code was sent to ana@example.com (valid 15 minutes)."]
    );
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 3, "required, code mailed, retry: {seen:#?}");
    assert!(
        seen[0].starts_with("POST /v1/accounts HTTP/1.1"),
        "{}",
        seen[0]
    );
    assert!(!seen[0].contains("email_code"), "{}", seen[0]);
    assert!(
        seen[1].starts_with("POST /v1/accounts/email-code HTTP/1.1"),
        "{}",
        seen[1]
    );
    assert!(
        seen[1].contains(r#""email":"ana@example.com""#),
        "{}",
        seen[1]
    );
    assert!(
        seen[2].starts_with("POST /v1/accounts HTTP/1.1"),
        "{}",
        seen[2]
    );
    assert!(seen[2].contains(r#""email_code":"123456""#), "{}", seen[2]);
}

#[tokio::test]
async fn init_sends_a_code_it_was_given() {
    let (url, seen) = mock_server(|_| (200, account_created())).await;
    let dir = tempfile::tempdir().unwrap();
    let store = local_store(&dir);

    init_interactive(
        &store,
        &InitParams {
            server_url: &url,
            email: "ana@example.com",
            device_name: "laptop",
            passphrase: "a long passphrase",
            invite_token: None,
            email_code: Some("777777"),
        },
        &mut ScriptedPrompt::new(true, &[]),
    )
    .await
    .unwrap();

    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1, "{seen:#?}");
    assert!(seen[0].contains(r#""email_code":"777777""#), "{}", seen[0]);
}

#[tokio::test]
async fn init_without_a_terminal_mails_a_code_and_says_how_to_rerun() {
    let (url, seen) = mock_server(|i| match i {
        0 => (403, verification_required()),
        _ => (200, code_sent(600)),
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let store = local_store(&dir);

    let err = init_interactive(
        &store,
        &InitParams {
            server_url: &url,
            email: "ana@example.com",
            device_name: "laptop",
            passphrase: "a long passphrase",
            invite_token: None,
            email_code: None,
        },
        &mut ScriptedPrompt::new(false, &[]),
    )
    .await
    .unwrap_err();

    let text = err.to_string();
    assert!(text.contains("no terminal"), "{text}");
    assert!(
        text.contains("a new code was sent to ana@example.com (valid 10 minutes)"),
        "{text}"
    );
    assert!(text.contains("rerun with `--email-code <CODE>`"), "{text}");
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2, "the code was requested: {seen:#?}");
    assert!(
        seen[1].starts_with("POST /v1/accounts/email-code HTTP/1.1"),
        "{}",
        seen[1]
    );
    assert!(load_identity(store.database()).unwrap().is_none());
}

#[tokio::test]
async fn init_reprompts_after_a_refused_code_and_gives_up_after_three() {
    let (url, seen) = mock_server(|i| match i {
        0 => (403, verification_required()),
        1 => (200, code_sent(900)),
        2..=4 => (403, invalid_code()),
        _ => (200, account_created()),
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let store = local_store(&dir);
    let mut prompt = ScriptedPrompt::new(true, &[Some("111111"), Some("222222"), Some("333333")]);

    let err = init_interactive(
        &store,
        &InitParams {
            server_url: &url,
            email: "ana@example.com",
            device_name: "laptop",
            passphrase: "a long passphrase",
            invite_token: None,
            email_code: None,
        },
        &mut prompt,
    )
    .await
    .unwrap_err();

    let text = err.to_string();
    assert!(
        text.contains("refused the verification code 3 times"),
        "{text}"
    );
    assert!(text.contains("`--email-code <CODE>`"), "{text}");
    assert_eq!(prompt.notices.len(), 3, "{:?}", prompt.notices);
    assert_eq!(
        prompt.notices[0],
        "A verification code was sent to ana@example.com (valid 15 minutes)."
    );
    assert_eq!(
        prompt.notices[1],
        "That code is wrong, expired or already used."
    );
    assert_eq!(prompt.notices[2], prompt.notices[1]);
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 5, "one code mailed, three refused: {seen:#?}");
    // Nothing half-set-up blocks the rerun the error asks for.
    assert!(load_identity(store.database()).unwrap().is_none());
}

#[tokio::test]
async fn an_empty_line_mails_a_new_code() {
    let (url, seen) = mock_server(|i| match i {
        0 => (403, verification_required()),
        1 | 2 => (200, code_sent(60)),
        _ => (200, account_created()),
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let store = local_store(&dir);
    let mut prompt = ScriptedPrompt::new(true, &[None, Some("424242")]);

    init_interactive(
        &store,
        &InitParams {
            server_url: &url,
            email: "ana@example.com",
            device_name: "laptop",
            passphrase: "a long passphrase",
            invite_token: None,
            email_code: None,
        },
        &mut prompt,
    )
    .await
    .unwrap();

    assert_eq!(prompt.notices.len(), 2);
    assert!(
        prompt
            .notices
            .iter()
            .all(|n| n.ends_with("(valid 1 minute).")),
        "{:?}",
        prompt.notices
    );
    let seen = seen.lock().unwrap();
    let mailed = seen
        .iter()
        .filter(|h| h.starts_with("POST /v1/accounts/email-code HTTP/1.1"))
        .count();
    assert_eq!(mailed, 2, "the empty line mailed one more: {seen:#?}");
}
