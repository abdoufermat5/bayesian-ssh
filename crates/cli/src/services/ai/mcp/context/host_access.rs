//! Host visibility, access grants and per-host enforcement facts.

use super::error::ToolError;
use super::run_context::{AccessGrant, FactsCache, ProbeOutcome, RunContext};
use crate::models::Connection;
use crate::services::ai::types::{Enforcement, ExecMode, HostFacts, JailKind, Scope};
use crate::services::ai::{jail, policy};
use anyhow::Result;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tokio::sync::watch;

enum ProbeSlot {
    Cached(Enforcement),
    Wait(watch::Receiver<Option<ProbeOutcome>>),
    Lead(watch::Sender<Option<ProbeOutcome>>),
}

/// Ensures an in-flight probe entry is always removed if the leader future is dropped/cancelled.
struct InFlightGuard<'a> {
    facts: &'a Mutex<FactsCache>,
    host: String,
    active: bool,
}

impl<'a> InFlightGuard<'a> {
    fn new(facts: &'a Mutex<FactsCache>, host: String) -> Self {
        Self {
            facts,
            host,
            active: true,
        }
    }

    fn finish(mut self, cache_enforcement: Option<Enforcement>) {
        self.active = false;
        let mut guard = self.facts.lock().unwrap_or_else(|e| e.into_inner());
        guard.in_flight.remove(&self.host);
        if let Some(e) = cache_enforcement {
            guard.cached.insert(self.host.clone(), e);
        }
    }
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        if self.active {
            let mut guard = self.facts.lock().unwrap_or_else(|e| e.into_inner());
            guard.in_flight.remove(&self.host);
        }
    }
}

impl RunContext {
    pub fn in_scope(&self, conn: &Connection) -> bool {
        if (self.deps.scope)(&self.policy, conn, self.tags_trusted(conn)) {
            return true;
        }
        let now = Instant::now();
        let Ok(mut grants) = self.access.lock() else {
            return false;
        };
        grants.retain(|g| g.expires > now);
        grants.iter().any(|g| {
            g.scope.hosts.iter().any(|h| h == &conn.name)
                || g.scope
                    .tags
                    .iter()
                    .any(|t| conn.tags.iter().any(|ct| ct == t))
        })
    }

    pub async fn visible_hosts(&self) -> Result<Vec<Connection>, ToolError> {
        let all = self.deps.hosts.list().await?;
        Ok(all.iter().filter(|c| self.in_scope(c)).cloned().collect())
    }

    /// Host by name or alias, only when in scope. Unknown and out-of-scope look the same to
    /// the agent; argument mistakes and probes never trip the circuit breaker.
    pub async fn resolve_host(&self, name: &str) -> Result<Connection, ToolError> {
        let all = self.deps.hosts.list().await?;
        let found = all
            .iter()
            .find(|c| c.name == name || c.aliases.iter().any(|a| a == name))
            .cloned();
        match found {
            Some(c) if self.in_scope(&c) => Ok(c),
            _ => Err(ToolError::Invalid(format!(
                "unknown host '{name}' (use list_hosts to see the hosts you can reach)"
            ))),
        }
    }

    /// Grant wider scope for a while (after an approved `request_access`).
    pub fn grant_access(&self, scope: Scope, duration: Duration) {
        if let Ok(mut g) = self.access.lock() {
            g.push(AccessGrant {
                scope,
                expires: Instant::now() + duration,
            });
        }
    }

    /// Enforcement facts for a host, probed once per run with per-host single-flight
    /// deduplication so concurrent tool calls to the same cold host share one probe.
    ///
    /// A probe that failed is *not* cached: caching "no jail, no certificates" would
    /// downgrade the host for the rest of the run after one network hiccup. The error is
    /// reported in [`HostFacts::probe_error`] and the next call tries again.
    pub async fn facts(&self, conn: &Connection) -> HostFacts {
        let (enforcement, probe_error) = loop {
            let slot = {
                let mut cache = self.facts.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(e) = cache.cached.get(&conn.name).cloned() {
                    ProbeSlot::Cached(e)
                } else if let Some(rx) = cache.in_flight.get(&conn.name).cloned() {
                    ProbeSlot::Wait(rx)
                } else {
                    let (tx, rx) = watch::channel(None);
                    cache.in_flight.insert(conn.name.clone(), rx);
                    ProbeSlot::Lead(tx)
                }
            };
            match slot {
                ProbeSlot::Cached(e) => break (e, None),
                ProbeSlot::Wait(mut rx) => {
                    if let Ok(val) = rx.wait_for(|v| v.is_some()).await
                        && let Some(outcome) = val.clone()
                    {
                        break outcome;
                    }
                    // Leader was cancelled before publishing; loop and claim leadership.
                }
                ProbeSlot::Lead(tx) => {
                    let guard = InFlightGuard::new(&self.facts, conn.name.clone());
                    let mut errors: Vec<String> = Vec::new();
                    let interactive_bastion = conn.use_kerberos && conn.bastion.is_some();
                    // One connection for the jail trials and the agent check: through a
                    // bastion each exec is another login.
                    let (jail_kind, agent_user) =
                        match jail::probe_with_agent(conn, self.deps.executor.as_ref()).await {
                            Ok(found) => found,
                            Err(e) => {
                                errors.push(format!("probe: {e:#}"));
                                (JailKind::None, false)
                            }
                        };
                    // A certificate makes the target login bssh-agent, which cannot pass
                    // through a bastion that logs in as the user: never promise it there.
                    let e = Enforcement {
                        jail: jail_kind,
                        certificates: !interactive_bastion
                            && crate::services::ai::cert::ca_available(&self.config)
                            && agent_user,
                        agent_user,
                    };
                    let error = if errors.is_empty() {
                        guard.finish(Some(e.clone()));
                        None
                    } else {
                        guard.finish(None);
                        Some(errors.join("; "))
                    };
                    let outcome = (e, error);
                    let _ = tx.send(Some(outcome.clone()));
                    break outcome;
                }
            }
        };
        let source = self.source_name(conn);
        HostFacts {
            name: conn.name.clone(),
            tags: conn.tags.clone(),
            tags_trusted: policy::tags_trusted(
                &self.config.ai.trusted_tag_sources,
                conn,
                source.as_deref(),
            )
            .is_trusted(),
            tag_source: source,
            enforcement,
            probe_error,
        }
    }

    /// The inventory source a connection came from, resolved once per source id.
    fn source_name(&self, conn: &Connection) -> Option<String> {
        let id = conn.source_id?;
        if let Ok(cache) = self.source_names.lock()
            && let Some(name) = cache.get(&id)
        {
            return name.clone();
        }
        let name = crate::services::ai::source_name(&self.config, conn);
        if let Ok(mut cache) = self.source_names.lock() {
            cache.insert(id, name.clone());
        }
        name
    }

    /// May this connection's tags relax the policy? Sources other than bssh's own
    /// connections count only when `ai.trusted_tag_sources` names them.
    fn tags_trusted(&self, conn: &Connection) -> policy::TagTrust {
        let source = self.source_name(conn);
        policy::tags_trusted(&self.config.ai.trusted_tag_sources, conn, source.as_deref())
    }

    /// Build [`HostFacts`] from local inventory metadata without opening an SSH probe.
    /// Used by non-executing tools such as `handoff_session`.
    pub fn host_facts_local(&self, conn: &Connection) -> HostFacts {
        let source = self.source_name(conn);
        HostFacts {
            name: conn.name.clone(),
            tags: conn.tags.clone(),
            tags_trusted: policy::tags_trusted(
                &self.config.ai.trusted_tag_sources,
                conn,
                source.as_deref(),
            )
            .is_trusted(),
            tag_source: source,
            enforcement: Enforcement::default(),
            probe_error: None,
        }
    }

    /// Set a host's enforcement without probing it (gateway-side knowledge, tests).
    pub async fn prime_enforcement(&self, host: &str, e: Enforcement) {
        let mut cache = self.facts.lock().unwrap_or_else(|e| e.into_inner());
        cache.cached.insert(host.to_string(), e);
    }

    /// Mode for read-only work: the host's jail, run as the low-privilege agent principal
    /// when the host trusts our CA (so deny paths are enforced by that user's permissions).
    pub fn read_mode(facts: &HostFacts) -> ExecMode {
        match facts.enforcement.jail {
            JailKind::None => ExecMode::Plain,
            k if facts.enforcement.certificates => ExecMode::JailedAsAgent(k),
            k => ExecMode::Jailed(k),
        }
    }

    /// Mode for writes: a forced-command certificate when the host trusts our CA.
    pub fn write_mode(facts: &HostFacts) -> ExecMode {
        if facts.enforcement.certificates {
            ExecMode::Certified
        } else {
            ExecMode::Plain
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::ai::mcp::context::{RunDeps, StaticHosts};
    use crate::services::ai::mcp::testkit::{
        FakeAudit, FakeBroker, FakeFiles, FakeTunnelOpener, MaskRedactor, SimpleAnalyzer, allow_all,
    };
    use crate::services::ai::types::{ExecLimits, ExecResult, Executor, Policy};
    use async_trait::async_trait;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use tokio::sync::Notify;

    struct BarrierExecutor {
        calls: AtomicUsize,
        fail: AtomicBool,
        started: Notify,
        release: Notify,
    }

    impl BarrierExecutor {
        fn new(fail: bool) -> Arc<Self> {
            Arc::new(Self {
                calls: AtomicUsize::new(0),
                fail: AtomicBool::new(fail),
                started: Notify::new(),
                release: Notify::new(),
            })
        }
    }

    #[async_trait]
    impl Executor for BarrierExecutor {
        async fn exec(
            &self,
            _conn: &Connection,
            _command: &str,
            _mode: ExecMode,
            _limits: ExecLimits,
        ) -> anyhow::Result<ExecResult> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.started.notify_one();
            self.release.notified().await;
            if self.fail.load(Ordering::SeqCst) {
                anyhow::bail!("simulated ssh hiccup");
            }
            Ok(ExecResult {
                stdout: "bssh-jail-landlock-ok\nbssh-jail-landlock-readonly\nbssh-agent-uid:yes\n"
                    .into(),
                stderr: String::new(),
                exit_code: Some(0),
                truncated: false,
                timed_out: false,
                duration_ms: 1,
            })
        }
    }

    fn make_ctx(
        exec: Arc<dyn Executor>,
        hosts: Vec<Connection>,
    ) -> (Arc<RunContext>, tempfile::TempDir) {
        let tmp = tempfile::tempdir().unwrap();
        let config = crate::config::AppConfig {
            database_path: tmp.path().join("bssh.db"),
            ..Default::default()
        };
        let deps = RunDeps {
            hosts: Arc::new(StaticHosts(hosts)),
            files: FakeFiles::new(),
            executor: exec,
            broker: FakeBroker::new(),
            analyzer: Arc::new(SimpleAnalyzer),
            redactor: Arc::new(MaskRedactor),
            engine: Arc::new(allow_all()),
            audit: FakeAudit::new(),
            scope: Arc::new(|_, _, _| true),
            elicitor: None,
            tunnels: FakeTunnelOpener::new(),
        };
        (
            RunContext::new(config, "default".into(), Policy::default(), deps),
            tmp,
        )
    }

    #[tokio::test]
    async fn concurrent_facts_calls_for_same_cold_host_coalesce_to_one_probe() {
        let exec = BarrierExecutor::new(false);
        let host = Connection::new("web-1".into(), "web-1.test".into(), "ops".into(), 22);
        let (ctx, _tmp) = make_ctx(exec.clone(), vec![host.clone()]);

        let mut tasks = Vec::new();
        for _ in 0..8 {
            let ctx = ctx.clone();
            let host = host.clone();
            tasks.push(tokio::spawn(async move { ctx.facts(&host).await }));
        }

        // Wait until the single leader probe starts, yield so followers queue behind it, then release.
        exec.started.notified().await;
        tokio::task::yield_now().await;
        tokio::time::sleep(Duration::from_millis(15)).await;
        assert_eq!(exec.calls.load(Ordering::SeqCst), 1);
        exec.release.notify_waiters();

        for t in tasks {
            let f = t.await.unwrap();
            assert_eq!(f.enforcement.jail, JailKind::Landlock);
            assert!(f.enforcement.agent_user);
            assert!(f.probe_error.is_none());
        }
        assert_eq!(exec.calls.load(Ordering::SeqCst), 1);

        // Subsequent warm call hits cache with zero extra probes.
        let warm = ctx.facts(&host).await;
        assert_eq!(warm.enforcement.jail, JailKind::Landlock);
        assert_eq!(exec.calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn failed_probe_coalesces_inflight_but_is_not_cached_for_retry() {
        let exec = BarrierExecutor::new(true);
        let host = Connection::new("flaky-1".into(), "flaky.test".into(), "ops".into(), 22);
        let (ctx, _tmp) = make_ctx(exec.clone(), vec![host.clone()]);

        let t1 = {
            let (ctx, host) = (ctx.clone(), host.clone());
            tokio::spawn(async move { ctx.facts(&host).await })
        };
        let t2 = {
            let (ctx, host) = (ctx.clone(), host.clone());
            tokio::spawn(async move { ctx.facts(&host).await })
        };

        exec.started.notified().await;
        tokio::time::sleep(Duration::from_millis(15)).await;
        exec.release.notify_waiters();

        let f1 = t1.await.unwrap();
        let f2 = t2.await.unwrap();
        assert!(f1.probe_error.is_some());
        assert!(f2.probe_error.is_some());
        assert_eq!(exec.calls.load(Ordering::SeqCst), 1);

        // Next call after failure retries and succeeds.
        exec.fail.store(false, Ordering::SeqCst);
        let retry = {
            let (ctx, host) = (ctx.clone(), host.clone());
            tokio::spawn(async move { ctx.facts(&host).await })
        };
        exec.started.notified().await;
        exec.release.notify_waiters();
        let f3 = retry.await.unwrap();
        assert!(f3.probe_error.is_none());
        assert_eq!(f3.enforcement.jail, JailKind::Landlock);
        assert_eq!(exec.calls.load(Ordering::SeqCst), 2);
    }
}
