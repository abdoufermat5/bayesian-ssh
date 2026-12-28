use super::*;

type DecideFn = dyn Fn(&ToolCall) -> Decision + Send + Sync;

pub struct FakeEngine(pub Box<DecideFn>);

impl PolicyEngine for FakeEngine {
    fn decide(
        &self,
        _p: &Policy,
        call: &ToolCall,
        _a: Option<&Analysis>,
        _h: &HostFacts,
    ) -> Decision {
        (self.0)(call)
    }
}

pub fn allow_all() -> FakeEngine {
    FakeEngine(Box::new(|_| Decision::Allow {
        reason: "test".into(),
    }))
}

/// Reads allowed, writes ask (out-of-band), like the observe/operate profiles.
pub fn ask_writes() -> FakeEngine {
    FakeEngine(Box::new(|c| {
        if c.tool.is_write() {
            Decision::Ask {
                tier: Tier::OutOfBand,
                reason: "write".into(),
            }
        } else {
            Decision::Allow {
                reason: "read".into(),
            }
        }
    }))
}

/// Read-only when the first word is a known reader.
pub struct SimpleAnalyzer;

impl Analyzer for SimpleAnalyzer {
    fn analyze(&self, command: &str) -> Analysis {
        let first = command.split_whitespace().next().unwrap_or("");
        let read = matches!(
            first,
            "cat"
                | "ls"
                | "df"
                | "free"
                | "ps"
                | "uptime"
                | "id"
                | "journalctl"
                | "tail"
                | "head"
                | "whoami"
        ) && !command.contains(';')
            && !command.contains('>');
        let tag = if read { RiskTag::Read } else { RiskTag::Write };
        Analysis {
            commands: Vec::new(),
            tags: [tag].into_iter().collect(),
            unknown_reason: None,
        }
    }
}

/// Replaces the literal `hunter2`.
pub struct MaskRedactor;

impl Redactor for MaskRedactor {
    fn redact(&self, text: &str) -> (String, Vec<Redaction>) {
        let n = text.matches("hunter2").count();
        if n == 0 {
            return (text.to_string(), Vec::new());
        }
        (
            text.replace("hunter2", "«redacted:vault-secret»"),
            vec![Redaction {
                kind: "vault-secret".into(),
                count: n,
            }],
        )
    }
}

pub fn conn(name: &str, tags: &[&str]) -> Connection {
    let mut c = Connection::new(
        name.into(),
        format!("{name}.example.test"),
        "deploy".into(),
        22,
    );
    c.tags = tags.iter().map(|t| t.to_string()).collect();
    c
}

/// A policy with generous budgets, so tests control limits themselves.
pub fn policy() -> Policy {
    Policy {
        scope: Scope {
            tags: vec!["prod".into()],
            hosts: vec![],
        },
        ..Policy::default()
    }
}

/// Recorded tunnel open in [`FakeTunnelOpener`], with an atomic flag flipped when torn down.
pub struct FakeTunnelRecord {
    pub host: String,
    pub remote_host: String,
    pub remote_port: u16,
    pub local_port: u16,
    pub closed: Arc<std::sync::atomic::AtomicBool>,
}

/// Fake tunnel opener that hands out deterministic loopback ports and records teardown.
pub struct FakeTunnelOpener {
    next_port: std::sync::atomic::AtomicU16,
    pub opened: Mutex<Vec<FakeTunnelRecord>>,
}

impl FakeTunnelOpener {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            next_port: std::sync::atomic::AtomicU16::new(41000),
            opened: Mutex::new(Vec::new()),
        })
    }

    pub fn open_count(&self) -> usize {
        self.opened.lock().unwrap().len()
    }

    pub fn live_count(&self) -> usize {
        self.opened
            .lock()
            .unwrap()
            .iter()
            .filter(|r| !r.closed.load(std::sync::atomic::Ordering::SeqCst))
            .count()
    }
}

#[async_trait]
impl TunnelOpener for FakeTunnelOpener {
    async fn open_local(
        &self,
        conn: &Connection,
        remote_host: &str,
        remote_port: u16,
    ) -> Result<OpenedTunnel> {
        let local_port = self
            .next_port
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let closed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();
        let closed_bg = closed.clone();
        tokio::spawn(async move {
            let _ = cancel_rx.await;
            closed_bg.store(true, std::sync::atomic::Ordering::SeqCst);
        });
        self.opened.lock().unwrap().push(FakeTunnelRecord {
            host: conn.name.clone(),
            remote_host: remote_host.to_string(),
            remote_port,
            local_port,
            closed,
        });
        Ok(OpenedTunnel {
            local_port,
            cancel_tx,
        })
    }
}

pub struct Kit {
    pub ctx: Arc<RunContext>,
    pub exec: Arc<FakeExecutor>,
    pub files: Arc<FakeFiles>,
    pub broker: Arc<FakeBroker>,
    pub audit: Arc<FakeAudit>,
    pub tunnels: Arc<FakeTunnelOpener>,
    /// Keeps the temp dir (ai_dir) alive for the test.
    pub _tmp: tempfile::TempDir,
}

/// Scope: every host except those tagged `hidden`.
pub fn kit(policy: Policy, engine: FakeEngine, hosts: Vec<Connection>) -> Kit {
    let tmp = tempfile::tempdir().unwrap();
    let mut config = AppConfig {
        database_path: tmp.path().join("bssh.db"),
        ..AppConfig::default()
    };
    config.ai.approval_timeout_secs = 5;
    let exec = FakeExecutor::new();
    let files = FakeFiles::new();
    let broker = FakeBroker::new();
    let audit = FakeAudit::new();
    let tunnels = FakeTunnelOpener::new();
    let deps = RunDeps {
        hosts: Arc::new(StaticHosts(hosts)),
        files: files.clone(),
        executor: exec.clone(),
        broker: broker.clone(),
        analyzer: Arc::new(SimpleAnalyzer),
        redactor: Arc::new(MaskRedactor),
        engine: Arc::new(engine),
        audit: audit.clone(),
        scope: Arc::new(|_p, c, _tags_trusted| !c.tags.iter().any(|t| t == "hidden")),
        elicitor: Some(Arc::new(McpElicitor::default())),
        tunnels: tunnels.clone(),
    };
    let ctx = RunContext::new(config, "default".into(), policy, deps);
    ctx.start("test-client 1.0");
    Kit {
        ctx,
        exec,
        files,
        broker,
        audit,
        tunnels,
        _tmp: tmp,
    }
}
