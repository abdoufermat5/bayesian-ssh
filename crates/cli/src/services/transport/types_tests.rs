use super::*;

#[test]
fn capped_buf_keeps_the_first_bytes() {
    let mut b = CappedBuf::new(Some(5));
    b.push(b"abc");
    assert!(!b.truncated());
    b.push(b"defgh");
    assert!(b.truncated());
    b.push(b"more");
    assert_eq!(b.into_vec(), b"abcde");
}

#[test]
fn capped_buf_exactly_at_the_cap_is_not_truncated() {
    let mut b = CappedBuf::new(Some(4));
    b.push(b"ab");
    b.push(b"cd");
    assert!(!b.truncated());
    assert_eq!(b.into_vec(), b"abcd");
}

#[test]
fn capped_buf_without_cap_keeps_everything() {
    let mut b = CappedBuf::new(None);
    b.push(&[7u8; 10_000]);
    assert!(!b.truncated());
    assert_eq!(b.into_vec().len(), 10_000);
}

#[test]
fn from_output_caps_each_stream_on_its_own() {
    let out = LimitedOutput::from_output(
        ExecOutput {
            stdout: vec![b'o'; 10],
            stderr: b"e".to_vec(),
            exit_code: 2,
        },
        Some(4),
    );
    assert_eq!(out.stdout, b"oooo");
    assert_eq!(out.stderr, b"e");
    assert!(out.truncated);
    assert_eq!(out.exit_code, Some(2));
}

#[test]
fn default_options_are_plain() {
    assert!(ExecOptions::default().is_plain());
    let limited = ExecOptions {
        timeout: Some(Duration::from_secs(1)),
        ..ExecOptions::default()
    };
    assert!(!limited.is_plain());
    let batch = ExecOptions {
        non_interactive: true,
        ..ExecOptions::default()
    };
    assert!(!batch.is_plain());
}

#[test]
fn cert_auth_debug_does_not_print_the_key() {
    let c = CertAuth {
        private_key_openssh: zeroize::Zeroizing::new("SECRET-KEY-MATERIAL".into()),
        certificate_openssh: "ssh-ed25519-cert-v01@openssh.com AAAA".into(),
    };
    assert!(!format!("{c:?}").contains("SECRET"));
}

/// A transport whose `exec` takes `delay` and returns fixed output; everything else
/// is unused by the default `exec_limited`.
struct Fake {
    delay: Duration,
    out: ExecOutput,
}

#[async_trait]
impl SshTransport for Fake {
    async fn open_shell(&self, _: &Connection, _: PtyIo) -> Result<ShellHandle, TransportError> {
        Err(TransportError::permanent(anyhow::anyhow!("unused")))
    }
    async fn exec(&self, _: &Connection, _: &str) -> Result<ExecOutput, TransportError> {
        tokio::time::sleep(self.delay).await;
        Ok(self.out.clone())
    }
    async fn open_sftp(&self, _: &Connection) -> Result<Box<dyn SftpSession>, TransportError> {
        Err(TransportError::permanent(anyhow::anyhow!("unused")))
    }
    async fn forward_local(
        &self,
        _: &Connection,
        _: &str,
        _: u16,
        _: &str,
        _: u16,
    ) -> Result<ForwardHandle, TransportError> {
        Err(TransportError::permanent(anyhow::anyhow!("unused")))
    }
    async fn forward_dynamic(
        &self,
        _: &Connection,
        _: &str,
        _: u16,
    ) -> Result<ForwardHandle, TransportError> {
        Err(TransportError::permanent(anyhow::anyhow!("unused")))
    }
    async fn run_interactive(
        &self,
        _: &Connection,
        _: Option<crate::services::recording::SharedRecorder>,
    ) -> Result<i32, TransportError> {
        Err(TransportError::permanent(anyhow::anyhow!("unused")))
    }
    fn name(&self) -> &'static str {
        "fake"
    }
}

fn conn() -> Connection {
    Connection::new("c".into(), "h.example".into(), "u".into(), 22)
}

fn fake(delay_ms: u64) -> Fake {
    Fake {
        delay: Duration::from_millis(delay_ms),
        out: ExecOutput {
            stdout: b"hello world".to_vec(),
            stderr: Vec::new(),
            exit_code: 0,
        },
    }
}

#[tokio::test]
async fn default_exec_limited_times_out() {
    let opts = ExecOptions {
        timeout: Some(Duration::from_millis(50)),
        ..ExecOptions::default()
    };
    let out = fake(5_000).exec_limited(&conn(), "x", &opts).await.unwrap();
    assert!(out.timed_out);
    assert_eq!(out.exit_code, None);
}

#[tokio::test]
async fn default_exec_limited_caps_output() {
    let opts = ExecOptions {
        max_output_bytes: Some(5),
        ..ExecOptions::default()
    };
    let out = fake(0).exec_limited(&conn(), "x", &opts).await.unwrap();
    assert_eq!(out.stdout, b"hello");
    assert!(out.truncated && !out.timed_out);
    assert_eq!(out.exit_code, Some(0));
}

#[tokio::test]
async fn default_exec_limited_refuses_what_it_cannot_enforce() {
    let opts = ExecOptions {
        non_interactive: true,
        ..ExecOptions::default()
    };
    assert!(fake(0).exec_limited(&conn(), "x", &opts).await.is_err());
}
