//! Target resolution and unattended execution guardrails for scheduled jobs.

use std::collections::HashSet;

use anyhow::Result;
use uuid::Uuid;

use crate::database::Database;
use crate::models::{
    Connection, ScheduleRunTarget, ScheduledJob, Snippet, SnippetRisk, SourceKind, TargetRunStatus,
    TargetSelector, is_prod_connection,
};

/// Result of resolving a [`TargetSelector`] against the inventory database.
#[derive(Debug, Clone, Default)]
pub struct ResolvedTargets {
    /// Connections eligible for guardrail evaluation.
    pub connections: Vec<Connection>,
    /// Targets rejected during resolution (missing IDs, stale, or console-only).
    pub pre_rejected_targets: Vec<ScheduleRunTarget>,
}

/// Result of applying job-level and per-host safety guardrails.
#[derive(Debug, Clone, Default)]
pub struct GuardrailEvaluation {
    /// Connections permitted to execute the scheduled action.
    pub allowed_connections: Vec<Connection>,
    /// Pre-rejected and guardrail-blocked target records to persist on the run.
    pub blocked_targets: Vec<ScheduleRunTarget>,
    /// Whole-job block reason (for example, a destructive snippet without `allow_destructive`).
    pub job_blocked_reason: Option<String>,
}

/// Resolve `selector` into eligible connections and pre-rejected target rows.
///
/// When `for_ssh_action` is `true`, console-only connections (`!has_ssh_host()`)
/// are rejected into `pre_rejected_targets` (for `Hosts`, `Tag`, and `Group`) or
/// excluded (for `AllHosts`). Stale connections (`stale_since.is_some()`) are
/// never placed into `connections`.
pub fn resolve_targets(
    db: &Database,
    selector: &TargetSelector,
    run_id: Uuid,
    for_ssh_action: bool,
) -> Result<ResolvedTargets> {
    let mut resolved = ResolvedTargets::default();

    match selector {
        TargetSelector::Hosts(ids) => {
            let mut seen = HashSet::with_capacity(ids.len());
            for id in ids {
                if !seen.insert(*id) {
                    continue;
                }
                match db.connection(&id.to_string())? {
                    Some(conn) => {
                        push_or_pre_reject(conn, run_id, for_ssh_action, &mut resolved);
                    }
                    None => {
                        resolved.pre_rejected_targets.push(make_target_record(
                            run_id,
                            id.to_string(),
                            Some(*id),
                            TargetRunStatus::Failed,
                            format!("connection {id} not found"),
                        ));
                    }
                }
            }
        }
        TargetSelector::Tag(tag) => {
            let Some(needle) = Connection::normalize_tag(tag) else {
                return Ok(resolved);
            };
            for conn in db.list_connections(None, false)? {
                if conn.tags.iter().any(|t| t.eq_ignore_ascii_case(&needle)) {
                    push_or_pre_reject(conn, run_id, for_ssh_action, &mut resolved);
                }
            }
        }
        TargetSelector::Group(group) => {
            let needle = group.trim();
            if needle.is_empty() {
                return Ok(resolved);
            }
            let matching_sources = matching_source_ids(db, needle)?;
            for conn in db.list_connections(None, false)? {
                if matches_group(&conn, needle, &matching_sources) {
                    push_or_pre_reject(conn, run_id, for_ssh_action, &mut resolved);
                }
            }
        }
        TargetSelector::AllHosts => {
            for conn in db.list_connections(None, false)? {
                if conn.stale_since.is_none() && (!for_ssh_action || conn.has_ssh_host()) {
                    resolved.connections.push(conn);
                }
            }
        }
        TargetSelector::WorkspaceLocal => {}
    }

    Ok(resolved)
}

/// Evaluate destructive-snippet, pending-change, and production guardrails.
pub fn evaluate_job_guardrails(
    job: &ScheduledJob,
    run_id: Uuid,
    resolved: &ResolvedTargets,
    snippet: Option<&Snippet>,
    env_name: &str,
) -> GuardrailEvaluation {
    let mut blocked_targets = resolved.pre_rejected_targets.clone();

    if let Some(snip) = snippet.filter(|s| s.risk == SnippetRisk::Destructive)
        && !job.allow_destructive
    {
        return GuardrailEvaluation {
            allowed_connections: Vec::new(),
            blocked_targets,
            job_blocked_reason: Some(format!(
                "snippet '{}' is marked destructive and allow_destructive is false",
                snip.name
            )),
        };
    }

    let mut allowed_connections = Vec::with_capacity(resolved.connections.len());
    for conn in &resolved.connections {
        if conn.pending_change.is_some() {
            blocked_targets.push(make_target_record(
                run_id,
                conn.name.clone(),
                Some(conn.id),
                TargetRunStatus::PendingChangeBlocked,
                "target has a pending route change awaiting confirmation".to_string(),
            ));
        } else if is_prod_connection(conn, env_name) && !job.allow_prod {
            blocked_targets.push(make_target_record(
                run_id,
                conn.name.clone(),
                Some(conn.id),
                TargetRunStatus::ProdBlocked,
                format!("target is production (env='{env_name}') and allow_prod is false"),
            ));
        } else {
            allowed_connections.push(conn.clone());
        }
    }

    GuardrailEvaluation {
        allowed_connections,
        blocked_targets,
        job_blocked_reason: None,
    }
}

fn push_or_pre_reject(
    conn: Connection,
    run_id: Uuid,
    for_ssh_action: bool,
    resolved: &mut ResolvedTargets,
) {
    if for_ssh_action && !conn.has_ssh_host() {
        resolved.pre_rejected_targets.push(make_target_record(
            run_id,
            conn.name,
            Some(conn.id),
            TargetRunStatus::Failed,
            "target has no SSH host (console-only)".to_string(),
        ));
    } else if conn.stale_since.is_some() {
        resolved.pre_rejected_targets.push(make_target_record(
            run_id,
            conn.name,
            Some(conn.id),
            TargetRunStatus::Failed,
            "target is stale".to_string(),
        ));
    } else {
        resolved.connections.push(conn);
    }
}

fn matching_source_ids(db: &Database, needle: &str) -> Result<HashSet<Uuid>> {
    let parsed_kind = needle.to_ascii_lowercase().parse::<SourceKind>().ok();
    let ids = db
        .list_sources()?
        .into_iter()
        .filter(|summary| {
            summary.source.name.eq_ignore_ascii_case(needle)
                || summary.source.kind.as_str().eq_ignore_ascii_case(needle)
                || parsed_kind == Some(summary.source.kind)
        })
        .map(|summary| summary.source.id)
        .collect();
    Ok(ids)
}

fn matches_group(conn: &Connection, needle: &str, matching_sources: &HashSet<Uuid>) -> bool {
    if conn
        .source_id
        .is_some_and(|sid| matching_sources.contains(&sid))
    {
        return true;
    }

    if let Some(meta) = &conn.provider_meta {
        let meta_match = [
            meta.pool.as_deref(),
            meta.cluster.as_deref(),
            meta.provider.as_deref(),
        ]
        .into_iter()
        .flatten()
        .any(|value| value.trim().eq_ignore_ascii_case(needle));
        if meta_match {
            return true;
        }
    }

    conn.tags.iter().any(|tag| {
        let trimmed = tag.trim();
        trimmed.eq_ignore_ascii_case(needle)
            || trimmed
                .strip_prefix("group:")
                .is_some_and(|rest| rest.trim().eq_ignore_ascii_case(needle))
    })
}

fn make_target_record(
    run_id: Uuid,
    target_name: String,
    connection_id: Option<Uuid>,
    status: TargetRunStatus,
    stderr_text: String,
) -> ScheduleRunTarget {
    ScheduleRunTarget {
        id: Uuid::new_v4(),
        run_id,
        target_name,
        connection_id,
        status,
        exit_code: None,
        duration_ms: None,
        stdout_text: String::new(),
        stderr_text,
        truncated: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppConfig;
    use crate::models::{
        AiAnalysisMode, ConcurrencyPolicy, JobAction, MissedRunPolicy, NotifyPolicy, PendingChange,
        ProviderMeta, ScheduleKind, ScheduleTimezone, Source,
    };
    use chrono::Utc;
    use tempfile::tempdir;

    fn open_db() -> (tempfile::TempDir, Database) {
        let dir = tempdir().expect("create tempdir");
        let cfg = AppConfig {
            database_path: dir.path().join("guardrails.db"),
            ..Default::default()
        };
        (dir, Database::new(&cfg).expect("open test db"))
    }

    fn make_conn(name: &str, host: &str, tags: &[&str]) -> Connection {
        let mut conn = Connection::new(name.into(), host.into(), "ops".into(), 22);
        conn.tags = tags.iter().map(|t| (*t).to_string()).collect();
        conn
    }

    fn make_job(target: TargetSelector) -> ScheduledJob {
        let now = Utc::now();
        ScheduledJob {
            id: Uuid::new_v4(),
            name: "test-job".into(),
            description: String::new(),
            enabled: true,
            schedule_kind: ScheduleKind::Cron,
            schedule_expr: "*/5 * * * *".into(),
            timezone: ScheduleTimezone::Utc,
            next_run_at: Some(now),
            last_run_at: None,
            action: JobAction::Command {
                command: "uptime".into(),
                shell: None,
            },
            target,
            allow_prod: false,
            allow_destructive: false,
            concurrency_policy: ConcurrencyPolicy::Skip,
            missed_run_policy: MissedRunPolicy::Skip,
            timeout_secs: 300,
            max_retries: 0,
            retry_backoff_secs: 30,
            ai_analysis_mode: AiAnalysisMode::Off,
            notify: NotifyPolicy::default(),
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn prod_blocked_and_allow_prod_behavior() {
        let run_id = Uuid::new_v4();
        let prod_tag = make_conn("api-prod", "10.0.1.10", &["prod"]);
        let staging = make_conn("api-stg", "10.0.2.10", &["staging"]);
        let resolved = ResolvedTargets {
            connections: vec![prod_tag, staging.clone()],
            pre_rejected_targets: Vec::new(),
        };

        let mut job = make_job(TargetSelector::AllHosts);
        let eval_default = evaluate_job_guardrails(&job, run_id, &resolved, None, "staging");
        assert!(eval_default.job_blocked_reason.is_none());
        assert_eq!(eval_default.allowed_connections.len(), 1);
        assert_eq!(eval_default.allowed_connections[0].id, staging.id);
        assert_eq!(eval_default.blocked_targets.len(), 1);
        assert_eq!(
            eval_default.blocked_targets[0].status,
            TargetRunStatus::ProdBlocked
        );

        let eval_prod_env = evaluate_job_guardrails(&job, run_id, &resolved, None, "production");
        assert!(eval_prod_env.allowed_connections.is_empty());
        assert_eq!(eval_prod_env.blocked_targets.len(), 2);
        assert!(
            eval_prod_env
                .blocked_targets
                .iter()
                .all(|t| t.status == TargetRunStatus::ProdBlocked)
        );

        job.allow_prod = true;
        let eval_allowed = evaluate_job_guardrails(&job, run_id, &resolved, None, "prod");
        assert_eq!(eval_allowed.allowed_connections.len(), 2);
        assert!(eval_allowed.blocked_targets.is_empty());
    }

    #[test]
    fn destructive_snippet_and_pending_change_guardrails() {
        let run_id = Uuid::new_v4();
        let mut changed = make_conn("web-1", "10.0.4.10", &["web"]);
        changed.pending_change = Some(PendingChange::detect(&changed, Utc::now()));
        let clean = make_conn("web-2", "10.0.4.11", &["web"]);
        let resolved = ResolvedTargets {
            connections: vec![changed.clone(), clean.clone()],
            pre_rejected_targets: Vec::new(),
        };
        let snip = Snippet::new(
            "prune-volumes".into(),
            "docker volume prune -f".into(),
            None,
            Vec::new(),
            Vec::new(),
            SnippetRisk::Destructive,
        );

        let mut job = make_job(TargetSelector::AllHosts);
        let blocked = evaluate_job_guardrails(&job, run_id, &resolved, Some(&snip), "dev");
        assert!(blocked.allowed_connections.is_empty());
        assert!(blocked.job_blocked_reason.is_some());

        job.allow_destructive = true;
        let eval = evaluate_job_guardrails(&job, run_id, &resolved, Some(&snip), "dev");
        assert!(eval.job_blocked_reason.is_none());
        assert_eq!(eval.allowed_connections.len(), 1);
        assert_eq!(eval.allowed_connections[0].id, clean.id);
        assert_eq!(eval.blocked_targets.len(), 1);
        assert_eq!(
            eval.blocked_targets[0].status,
            TargetRunStatus::PendingChangeBlocked
        );
        assert_eq!(eval.blocked_targets[0].connection_id, Some(changed.id));
    }

    #[test]
    fn resolve_targets_rejects_console_only_stale_and_missing_hosts() {
        let (_dir, db) = open_db();
        let run_id = Uuid::new_v4();

        let ok_conn = make_conn("ssh-ok", "10.0.5.10", &["Web"]);
        let console_conn = make_conn("pve-console", "pve://node/101", &["Web"]);
        let mut stale_conn = make_conn("stale-box", "10.0.5.11", &["Web"]);
        stale_conn.stale_since = Some(Utc::now());
        db.add_connection(&ok_conn).unwrap();
        db.add_connection(&console_conn).unwrap();
        db.add_connection(&stale_conn).unwrap();

        let missing_id = Uuid::new_v4();
        let by_hosts = resolve_targets(
            &db,
            &TargetSelector::Hosts(vec![ok_conn.id, console_conn.id, stale_conn.id, missing_id]),
            run_id,
            true,
        )
        .unwrap();
        assert_eq!(by_hosts.connections.len(), 1);
        assert_eq!(by_hosts.connections[0].id, ok_conn.id);
        assert_eq!(by_hosts.pre_rejected_targets.len(), 3);
        assert!(
            by_hosts
                .pre_rejected_targets
                .iter()
                .all(|t| t.status == TargetRunStatus::Failed)
        );
        assert_eq!(
            by_hosts.pre_rejected_targets[0].stderr_text,
            "target has no SSH host (console-only)"
        );
        assert_eq!(
            by_hosts.pre_rejected_targets[1].stderr_text,
            "target is stale"
        );
        assert_eq!(
            by_hosts.pre_rejected_targets[2].connection_id,
            Some(missing_id)
        );

        let by_tag =
            resolve_targets(&db, &TargetSelector::Tag("web".into()), run_id, true).unwrap();
        assert_eq!(by_tag.connections.len(), 1);
        assert_eq!(by_tag.pre_rejected_targets.len(), 2);

        let all_ssh = resolve_targets(&db, &TargetSelector::AllHosts, run_id, true).unwrap();
        assert_eq!(all_ssh.connections.len(), 1);
        assert_eq!(all_ssh.connections[0].id, ok_conn.id);
        assert!(all_ssh.pre_rejected_targets.is_empty());

        let all_non_ssh = resolve_targets(&db, &TargetSelector::AllHosts, run_id, false).unwrap();
        assert_eq!(all_non_ssh.connections.len(), 2);

        let local = resolve_targets(&db, &TargetSelector::WorkspaceLocal, run_id, true).unwrap();
        assert!(local.connections.is_empty() && local.pre_rejected_targets.is_empty());
    }

    #[test]
    fn resolve_targets_group_matches_source_provider_meta_and_tags() {
        let (_dir, db) = open_db();
        let run_id = Uuid::new_v4();
        let source = Source::new(
            "eu-proxmox".into(),
            SourceKind::Proxmox,
            serde_json::json!({}),
        );
        db.add_source(&source).unwrap();

        let mut from_source = make_conn("vm-1", "10.0.6.10", &[]);
        from_source.source_id = Some(source.id);

        let mut by_pool = make_conn("vm-2", "10.0.6.11", &[]);
        by_pool.provider_meta = Some(ProviderMeta {
            pool: Some("db-pool".into()),
            cluster: Some("eu-west".into()),
            provider: Some("aws".into()),
            ..Default::default()
        });

        let by_tag = make_conn("vm-3", "10.0.6.12", &["group:edge"]);
        db.add_connection(&from_source).unwrap();
        db.add_connection(&by_pool).unwrap();
        db.add_connection(&by_tag).unwrap();

        for (grp, expected_id) in [
            ("EU-PROXMOX", from_source.id),
            ("pve", from_source.id),
            ("db-pool", by_pool.id),
            ("eu-west", by_pool.id),
            ("aws", by_pool.id),
            ("edge", by_tag.id),
        ] {
            let res =
                resolve_targets(&db, &TargetSelector::Group(grp.into()), run_id, true).unwrap();
            assert_eq!(res.connections.len(), 1, "expected match for {grp}");
            assert_eq!(res.connections[0].id, expected_id);
        }
    }
}
