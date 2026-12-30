//! Tunnel health and AI summary scheduled job executors.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::net::TcpStream;
use tokio::sync::{Semaphore, watch};
use tokio::task::JoinSet;
use uuid::Uuid;

use super::{
    ExecutionOutcome, TargetMeta, elapsed_ms, failed_outcome, make_target, ok_outcome,
    summarize_targets,
};
use crate::cli::utils::MAX_PARALLEL_HOSTS;
use crate::config::{AppConfig, HostKeyPolicy};
use crate::database::Database;
use crate::models::{
    Connection, RunStatus, ScheduleRunTarget, ScheduledJob, TargetRunStatus, Tunnel, TunnelKind,
    TunnelRuntimeState, is_prod_connection,
};
use crate::services::scheduler::ai::generate_ai_summary;
use crate::services::tunnel::{TunnelSupervisor, validate_tunnel};

pub(super) async fn execute_tunnel_health(
    db: &Database,
    config: &AppConfig,
    job: &ScheduledJob,
    run_id: Uuid,
    dry_run: bool,
    tunnel_ids: &[Uuid],
    auto_restart: bool,
) -> ExecutionOutcome {
    let all = match db.list_tunnels() {
        Ok(t) => t,
        Err(e) => return failed_outcome(format!("failed to list tunnels: {e:#}")),
    };
    let mut targets = Vec::new();
    let selected: Vec<Tunnel> = if tunnel_ids.is_empty() {
        all
    } else {
        let req: HashSet<Uuid> = tunnel_ids.iter().copied().collect();
        let found: HashSet<Uuid> = all.iter().map(|t| t.id).collect();
        for id in &req {
            if !found.contains(id) {
                targets.push(make_target(
                    run_id,
                    &id.to_string(),
                    TargetRunStatus::Failed,
                    TargetMeta::default(),
                    "",
                    &format!("tunnel {id} not found"),
                ));
            }
        }
        all.into_iter().filter(|t| req.contains(&t.id)).collect()
    };

    if selected.is_empty() && targets.is_empty() {
        return ok_outcome("no saved tunnels to check".to_string(), targets);
    }

    // Pre-fetch referenced connections sequentially on the caller thread so
    // per-tunnel health probes can run concurrently without sharing `&Database`.
    let mut conn_map: HashMap<Uuid, std::result::Result<Option<Connection>, String>> =
        HashMap::new();
    if auto_restart && !dry_run {
        for tunnel in &selected {
            conn_map.entry(tunnel.connection_id).or_insert_with(|| {
                db.connection(&tunnel.connection_id.to_string())
                    .map_err(|e| format!("connection lookup failed: {e:#}"))
            });
        }
    }

    let config = Arc::new(config.clone());
    let job = Arc::new(job.clone());
    let semaphore = Arc::new(Semaphore::new(MAX_PARALLEL_HOSTS));
    let mut set = JoinSet::new();

    for (idx, tunnel) in selected.into_iter().enumerate() {
        let config = Arc::clone(&config);
        let job = Arc::clone(&job);
        let semaphore = Arc::clone(&semaphore);
        let prefetched_conn = conn_map.get(&tunnel.connection_id).cloned();
        set.spawn(async move {
            let _permit = semaphore.acquire_owned().await.ok();
            let target = check_one_tunnel(
                prefetched_conn,
                &config,
                &job,
                run_id,
                dry_run,
                tunnel,
                auto_restart,
            )
            .await;
            (idx, target)
        });
    }

    let mut checked = Vec::new();
    while let Some(joined) = set.join_next().await {
        if let Ok(entry) = joined {
            checked.push(entry);
        }
    }
    checked.sort_by_key(|(idx, _)| *idx);
    targets.extend(checked.into_iter().map(|(_, target)| target));
    summarize_targets(targets, "tunnel health")
}

async fn check_one_tunnel(
    prefetched_conn: Option<std::result::Result<Option<Connection>, String>>,
    config: &AppConfig,
    job: &ScheduledJob,
    run_id: Uuid,
    dry_run: bool,
    tunnel: Tunnel,
    auto_restart: bool,
) -> ScheduleRunTarget {
    let mut meta = TargetMeta::conn(tunnel.connection_id);
    if let Err(err) = validate_tunnel(&tunnel) {
        return make_target(
            run_id,
            &tunnel.name,
            TargetRunStatus::Failed,
            meta,
            "",
            &format!("invalid tunnel: {err:#}"),
        );
    }
    if dry_run {
        let msg = format!(
            "dry-run: would probe {}:{} (auto_restart={auto_restart})",
            tunnel.bind_host, tunnel.bind_port
        );
        return make_target(
            run_id,
            &tunnel.name,
            TargetRunStatus::DryRun,
            meta,
            &msg,
            "",
        );
    }
    if tunnel.kind == TunnelKind::Remote {
        meta.exit_code = Some(0);
        return make_target(
            run_id,
            &tunnel.name,
            TargetRunStatus::Succeeded,
            meta,
            "remote tunnel validated",
            "",
        );
    }
    let started = Instant::now();
    if tcp_probe(&tunnel.bind_host, tunnel.bind_port, Duration::from_secs(3)).await {
        meta.exit_code = Some(0);
        meta.duration_ms = Some(elapsed_ms(started));
        let msg = format!(
            "healthy: {}:{} listening",
            tunnel.bind_host, tunnel.bind_port
        );
        return make_target(
            run_id,
            &tunnel.name,
            TargetRunStatus::Succeeded,
            meta,
            &msg,
            "",
        );
    }
    if !auto_restart {
        meta.exit_code = Some(1);
        meta.duration_ms = Some(elapsed_ms(started));
        let msg = format!("tunnel down on {}:{}", tunnel.bind_host, tunnel.bind_port);
        return make_target(
            run_id,
            &tunnel.name,
            TargetRunStatus::Failed,
            meta,
            "",
            &msg,
        );
    }

    let conn = match prefetched_conn {
        Some(Ok(Some(c))) => c,
        Some(Ok(None)) | None => {
            meta.duration_ms = Some(elapsed_ms(started));
            return make_target(
                run_id,
                &tunnel.name,
                TargetRunStatus::Failed,
                meta,
                "",
                &format!("connection {} not found", tunnel.connection_id),
            );
        }
        Some(Err(err_msg)) => {
            meta.duration_ms = Some(elapsed_ms(started));
            return make_target(
                run_id,
                &tunnel.name,
                TargetRunStatus::Failed,
                meta,
                "",
                &err_msg,
            );
        }
    };
    if conn.pending_change.is_some() {
        return make_target(
            run_id,
            &tunnel.name,
            TargetRunStatus::PendingChangeBlocked,
            meta,
            "",
            "connection has a pending route change",
        );
    }
    if is_prod_connection(&conn, &config.environment) && !job.allow_prod {
        return make_target(
            run_id,
            &tunnel.name,
            TargetRunStatus::ProdBlocked,
            meta,
            "",
            "production connection blocked (allow_prod=false)",
        );
    }

    let mut cfg = config.clone();
    cfg.transport.strict_host_key_checking = HostKeyPolicy::Strict.as_str().to_string();
    let mut sup = TunnelSupervisor::new(cfg);
    let probe_res = match sup.start(tunnel.clone(), conn) {
        Ok(mut rx) => {
            wait_tunnel_active(&mut rx, Duration::from_secs(job.timeout_secs.clamp(1, 15))).await
        }
        Err(e) => Err(format!("{e:#}")),
    };
    sup.stop_all().await;
    meta.duration_ms = Some(elapsed_ms(started));
    match probe_res {
        Ok(msg) => {
            meta.exit_code = Some(0);
            make_target(
                run_id,
                &tunnel.name,
                TargetRunStatus::Succeeded,
                meta,
                &msg,
                "",
            )
        }
        Err(err) => {
            meta.exit_code = Some(1);
            make_target(
                run_id,
                &tunnel.name,
                TargetRunStatus::Failed,
                meta,
                "",
                &err,
            )
        }
    }
}

async fn wait_tunnel_active(
    rx: &mut watch::Receiver<TunnelRuntimeState>,
    timeout: Duration,
) -> std::result::Result<String, String> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        match rx.borrow_and_update().clone() {
            TunnelRuntimeState::Active { .. } => {
                return Ok("tunnel restarted and verified active".to_string());
            }
            TunnelRuntimeState::Failed { reason, .. } => {
                return Err(format!("tunnel restart failed: {reason}"));
            }
            TunnelRuntimeState::Reconnecting { last_error, .. } => {
                return Err(format!("tunnel unstable: {last_error}"));
            }
            TunnelRuntimeState::Stopped => return Err("tunnel stopped".to_string()),
            TunnelRuntimeState::Starting => {}
        }
        let now = tokio::time::Instant::now();
        if now >= deadline
            || tokio::time::timeout(deadline - now, rx.changed())
                .await
                .is_err()
        {
            return Err("timed out waiting for tunnel to become active".to_string());
        }
    }
}

pub(super) struct AiSummaryOpts {
    pub lookback_hours: u32,
    pub include_pqc: bool,
    pub include_failed_runs: bool,
    pub use_llm: bool,
}

pub(super) async fn execute_ai_summary(
    db: &Database,
    config: &AppConfig,
    run_id: Uuid,
    dry_run: bool,
    opts: AiSummaryOpts,
) -> ExecutionOutcome {
    if dry_run {
        let msg = format!(
            "dry-run: would generate AI summary (lookback={}h, pqc={}, failed={}, llm={})",
            opts.lookback_hours, opts.include_pqc, opts.include_failed_runs, opts.use_llm
        );
        return ok_outcome(
            msg.clone(),
            vec![make_target(
                run_id,
                "ai-summary",
                TargetRunStatus::DryRun,
                TargetMeta::default(),
                &msg,
                "",
            )],
        );
    }

    let started = Instant::now();
    match generate_ai_summary(
        db,
        config,
        opts.lookback_hours,
        opts.include_pqc,
        opts.include_failed_runs,
        opts.use_llm,
    )
    .await
    {
        Ok((text, diag)) => {
            let mut full = text.clone();
            if let Some(d) = diag {
                full.push_str(&format!("\nDiagnosis: {} ({})", d.root_cause, d.risk_level));
            }
            let summary = text
                .lines()
                .next()
                .unwrap_or("AI summary generated")
                .to_string();
            ok_outcome(
                summary,
                vec![make_target(
                    run_id,
                    "ai-summary",
                    TargetRunStatus::Succeeded,
                    TargetMeta::timed(elapsed_ms(started), Some(0)),
                    &full,
                    "",
                )],
            )
        }
        Err(err) => {
            let msg = format!("{err:#}");
            ExecutionOutcome {
                status: RunStatus::Failed,
                summary: format!("AI summary failed: {msg}"),
                error_message: Some(msg.clone()),
                targets: vec![make_target(
                    run_id,
                    "ai-summary",
                    TargetRunStatus::Failed,
                    TargetMeta::timed(elapsed_ms(started), None),
                    "",
                    &msg,
                )],
            }
        }
    }
}

async fn tcp_probe(host: &str, port: u16, timeout: Duration) -> bool {
    let addr = (host.trim_matches(['[', ']']), port);
    matches!(
        tokio::time::timeout(timeout, TcpStream::connect(addr)).await,
        Ok(Ok(_))
    )
}
