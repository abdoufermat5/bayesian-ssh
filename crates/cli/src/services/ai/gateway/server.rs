use super::*;

// ---------------------------------------------------------------- MCP seam

/// What the MCP core needs from the gateway to build a `RunContext`: the
/// effective policy (admin-signed), the approval broker, the executor config.
pub struct GatewayContext {
    /// Config of the main database (hosts, local CA, runs store).
    pub config: AppConfig,
    pub team_id: Uuid,
    pub agent: String,
    pub policy_name: String,
    pub policy: Policy,
    pub policy_hash: String,
    pub broker: Arc<dyn ApprovalBroker>,
}

/// Mounts the MCP server for one gateway, under `/mcp` behind the token check.
/// Production uses `mcp::RmcpBackend` (rmcp's streamable HTTP service around
/// `mcp::build_server`); tests mount small fakes.
pub trait McpBackend: Send + Sync {
    fn router(&self, ctx: GatewayContext) -> Result<Router>;
}

/// A backend without MCP, for tests of the auth layer: answers 501 once a
/// request got through.
#[cfg(test)]
pub struct UnwiredMcp;

#[cfg(test)]
impl McpBackend for UnwiredMcp {
    fn router(&self, _ctx: GatewayContext) -> Result<Router> {
        Ok(Router::new().fallback(|| async {
            json_error(
                StatusCode::NOT_IMPLEMENTED,
                "the MCP server core is not wired into this build of the gateway",
            )
        }))
    }
}

// ---------------------------------------------------------------- serve

#[derive(Debug, Clone)]
pub struct ServeOptions {
    pub listen: String,
    /// `<team>/<agent>`.
    pub agent: String,
    /// Allow a non-loopback address (behind a TLS-terminating proxy or on a private network).
    pub allow_remote: bool,
}

/// How often the gateway re-syncs the vault, re-checks the policy and the agent's membership.
const WATCH_INTERVAL: Duration = Duration::from_secs(60);

/// Which addresses the gateway may listen on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bind {
    LoopbackOnly,
    AnyAddress,
}

/// Parse `--listen` and refuse a non-loopback address unless `bind` allows it.
///
/// # Errors
/// The address does not parse, or is not loopback while `bind` is [`Bind::LoopbackOnly`].
pub fn check_listen(listen: &str, bind: Bind) -> Result<SocketAddr> {
    let addr: SocketAddr = listen
        .parse()
        .with_context(|| format!("invalid --listen '{listen}' (expected ip:port)"))?;
    if !addr.ip().is_loopback() && bind == Bind::LoopbackOnly {
        bail!(
            "refusing to listen on {addr}: the gateway speaks plain HTTP. Keep it on localhost \
             and put a reverse proxy with TLS in front (nginx, caddy), or pass --allow-remote \
             if the network is trusted"
        );
    }
    Ok(addr)
}

/// The gateway's hosts all come from the team vault, whose tags any member can edit, so
/// they only widen the scope when `ai.trusted_tag_sources` names the team's source. A
/// policy scoped by tags would otherwise see no host at all: say so at startup.
pub(super) fn untrusted_scope_tags_warning(
    policy: &Policy,
    team_source: Option<&str>,
    trusted_sources: &[String],
) -> Option<String> {
    let tags: Vec<&str> = policy
        .scope
        .tags
        .iter()
        .map(String::as_str)
        .filter(|t| *t != super::super::policy::ALL_HOSTS)
        .collect();
    if tags.is_empty() || team_source.is_some_and(|s| trusted_sources.iter().any(|t| t == s)) {
        return None;
    }
    let source = team_source.unwrap_or("<the team's source>");
    Some(format!(
        "the policy scopes hosts by tag ({}), but tags from source '{source}' are ignored for \
         scope: any team member can edit them. Scope by host name (scope.hosts), or add \
         '{source}' to ai.trusted_tag_sources if you trust every member's edits",
        tags.join(", ")
    ))
}

/// Run the gateway until Ctrl-C.
pub async fn serve(config: AppConfig, opts: ServeOptions, backend: &dyn McpBackend) -> Result<()> {
    let addr = check_listen(
        &opts.listen,
        if opts.allow_remote {
            Bind::AnyAddress
        } else {
            Bind::LoopbackOnly
        },
    )?;
    let cred = crate::services::teams::agent::find_credential(&config, &opts.agent)?;
    let runtime = Arc::new(AgentRuntime::new(cred)?);
    runtime
        .check_active()
        .await
        .context("checking the agent's team membership")?;
    let (agent_config, store) = runtime.open_store(&config)?;
    let refreshed = runtime
        .refresh(&config, &agent_config, &store)
        .await
        .context("syncing the team vault and the signed policy")?;
    teams::set_agent_context(Some(AgentContext {
        agent_config: agent_config.clone(),
        team_id: runtime.cred.team_id,
        agent_name: runtime.cred.agent_name.clone(),
    }));

    let team_source = crate::database::Database::new(&agent_config)
        .and_then(|db| crate::services::teams::session::local_teams(&db))
        .ok()
        .and_then(|teams| {
            teams
                .into_iter()
                .find(|(id, _)| *id == runtime.cred.team_id)
                .map(|(_, source)| source.name)
        });
    if let Some(warning) = untrusted_scope_tags_warning(
        &refreshed.policy.policy,
        team_source.as_deref(),
        &config.ai.trusted_tag_sources,
    ) {
        eprintln!("warning: {warning}");
    }

    let state = GatewayState::new(TokenVerifier::for_credential(&runtime.cred)?);
    let ctx = GatewayContext {
        config: config.clone(),
        team_id: runtime.cred.team_id,
        agent: runtime.cred.agent_name.clone(),
        policy_name: runtime.cred.policy.clone(),
        policy: refreshed.policy.policy.clone(),
        policy_hash: refreshed.policy.hash.clone(),
        broker: Arc::new(RelayBroker::from_runtime(&runtime, &config)),
    };
    let app = router(state.clone(), backend.router(ctx)?);

    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .with_context(|| format!("binding {addr}"))?;
    println!(
        "bssh ai gateway for {} on http://{} ({} hosts, policy '{}' v{})",
        runtime.cred.id(),
        listener.local_addr()?,
        refreshed.hosts,
        runtime.cred.policy,
        watcher_version(&runtime, &config),
    );
    println!("Tokens: bssh ai token {} --ttl 1h", runtime.cred.id());
    // The watcher holds the (non-Send) Teams store, so it shares this task.
    let http = axum::serve(listener, app).with_graceful_shutdown(async {
        let _ = tokio::signal::ctrl_c().await;
    });
    let result = tokio::select! {
        r = http => r.map_err(anyhow::Error::from),
        _ = watch(runtime.clone(), config.clone(), agent_config, state.clone(), refreshed.policy) => Ok(()),
    };
    teams::set_agent_context(None);
    result
}

fn watcher_version(runtime: &AgentRuntime, config: &AppConfig) -> u64 {
    crate::services::teams::agent::load_min_version(
        &crate::services::ai::ai_dir(config).join("agents"),
        &runtime.cred,
        &runtime.cred.policy,
    )
}

/// Revocation and policy watch: an admin removing the agent is the kill
/// switch, a re-signed policy needs a restart (logged), and the same sync
/// uploads the queued audit events.
async fn watch(
    runtime: Arc<AgentRuntime>,
    config: AppConfig,
    agent_config: AppConfig,
    state: Arc<GatewayState>,
    running: VerifiedPolicy,
) {
    // The store is not Send across awaits on every platform build: reopen per tick.
    loop {
        tokio::time::sleep(WATCH_INTERVAL).await;
        match runtime.check_active().await {
            Ok(()) => {}
            Err(e) => {
                let gone = e
                    .downcast_ref::<crate::services::teams::client::TeamsError>()
                    .is_some_and(|t| {
                        matches!(
                            t.code(),
                            Some(bssh_teams_proto::api::ErrorCode::Forbidden)
                                | Some(bssh_teams_proto::api::ErrorCode::Unauthorized)
                        )
                    })
                    || e.to_string().contains("no longer part of the team");
                if gone {
                    tracing::error!("agent revoked, refusing all calls: {e}");
                    state.revoked.store(true, Ordering::Relaxed);
                } else {
                    tracing::warn!("membership check failed: {e}");
                }
                continue;
            }
        }
        let Ok(store) = crate::services::teams::TeamsStore::open(&agent_config) else {
            continue;
        };
        match runtime.refresh(&config, &agent_config, &store).await {
            Ok(r) if r.policy.signed.version != running.signed.version => {
                tracing::warn!(
                    "policy re-signed (v{} -> v{}): restart the gateway to apply it",
                    running.signed.version,
                    r.policy.signed.version
                );
            }
            Ok(_) => {}
            Err(e) => tracing::warn!("gateway refresh failed: {e:#}"),
        }
    }
}
