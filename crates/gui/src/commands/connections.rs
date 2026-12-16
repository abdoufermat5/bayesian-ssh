use super::CommandError;
use super::open_db_and_config;
pub(crate) use bayesian_ssh::models::validate_connection_fields;
use bayesian_ssh::models::{Connection, RouteValues, Session, SessionStatus};
use chrono::Utc;
use std::collections::HashMap;
use uuid::Uuid;

fn friendly_db_error(e: impl std::fmt::Display) -> CommandError {
    let msg = e.to_string();
    if msg.contains("UNIQUE constraint failed") {
        "A connection with this name already exists.".into()
    } else {
        msg.into()
    }
}

#[tauri::command]
pub async fn get_connections(
    query: Option<String>,
    tag_filter: Option<String>,
) -> Result<Vec<Connection>, CommandError> {
    tokio::task::spawn_blocking(move || {
        let (db, config) = open_db_and_config()?;

        if let Some(q) = query
            && !q.trim().is_empty()
        {
            return db
                .search_connections(&q, 100, &config.search_mode)
                .map_err(friendly_db_error);
        }

        db.list_connections(tag_filter.as_deref(), false)
            .map_err(friendly_db_error)
    })
    .await
    .map_err(|e| CommandError::from(format!("Background task failed: {e}")))?
}

#[tauri::command]
pub async fn predict_connections(
    limit: Option<usize>,
) -> Result<Vec<bayesian_ssh::database::Prediction>, CommandError> {
    tokio::task::spawn_blocking(move || {
        let (db, config) = open_db_and_config()?;
        let ctx = if config.prediction.enabled {
            bayesian_ssh::database::RankContext::current_without_cwd(&db)
        } else {
            bayesian_ssh::database::RankContext::default()
        };
        db.predict(&ctx, limit.unwrap_or(3))
            .map_err(friendly_db_error)
    })
    .await
    .map_err(|e| CommandError::from(format!("Background task failed: {e}")))?
}

/// Structured Bayesian ranking explanation matching `bssh why`.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct ConnectionRankExplanationDto {
    pub connection_id: String,
    pub connection_name: String,
    pub host: String,
    pub user: String,
    pub last_used: Option<String>,
    pub query: Option<String>,
    pub score: f64,
    pub rank: usize,
    pub total_connections: usize,
    pub prediction_enabled: bool,
    pub capture_cwd: bool,
    pub reason: String,
    pub prev_connection_name: Option<String>,
    pub breakdown: bayesian_ssh::database::ScoreBreakdown,
    pub context: bayesian_ssh::database::RankContext,
}

fn build_rank_explanation(
    db: &bayesian_ssh::database::Database,
    config: &bayesian_ssh::config::AppConfig,
    name_or_id: &str,
    query: Option<&str>,
    captured: bayesian_ssh::database::RankContext,
) -> Result<ConnectionRankExplanationDto, CommandError> {
    let connection = db
        .connection_or_alias(name_or_id)
        .map_err(friendly_db_error)?
        .ok_or_else(|| CommandError::from(format!("Connection '{name_or_id}' not found")))?;

    let disabled_ctx = bayesian_ssh::database::RankContext::default();
    let rank_ctx = if config.prediction.enabled {
        &captured
    } else {
        &disabled_ctx
    };

    let trimmed_query = query.map(str::trim).filter(|q| !q.is_empty());
    let (pred, rank, total_connections) = db
        .explain_connection_with_query(&connection, rank_ctx, trimmed_query)
        .map_err(friendly_db_error)?;

    let prev_connection_name = captured
        .prev_connection_id
        .and_then(|id| db.connection(&id.to_string()).ok().flatten())
        .map(|c| c.name);

    let reason = pred.format_reason(rank_ctx, prev_connection_name.as_deref());

    Ok(ConnectionRankExplanationDto {
        connection_id: connection.id.to_string(),
        connection_name: connection.name,
        host: connection.host,
        user: connection.user,
        last_used: connection.last_used.map(|dt| dt.to_rfc3339()),
        query: trimmed_query.map(str::to_string),
        score: pred.score,
        rank,
        total_connections,
        prediction_enabled: config.prediction.enabled,
        capture_cwd: config.prediction.capture_cwd,
        reason,
        prev_connection_name,
        breakdown: pred.breakdown,
        context: captured,
    })
}

#[tauri::command]
pub async fn explain_connection_rank(
    name_or_id: String,
    query: Option<String>,
) -> Result<ConnectionRankExplanationDto, CommandError> {
    tokio::task::spawn_blocking(move || {
        let (db, config) = open_db_and_config()?;
        let captured = bayesian_ssh::database::RankContext::current_without_cwd(&db);
        build_rank_explanation(&db, &config, &name_or_id, query.as_deref(), captured)
    })
    .await
    .map_err(|e| CommandError::from(format!("Background task failed: {e}")))?
}

#[tauri::command]
#[expect(
    clippy::too_many_arguments,
    reason = "tauri command arguments map 1:1 to frontend invoke fields"
)]
pub async fn add_connection(
    name: String,
    host: String,
    user: Option<String>,
    port: Option<u16>,
    kerberos: Option<bool>,
    bastion: Option<String>,
    bastion_user: Option<String>,
    key_path: Option<String>,
    tags: Vec<String>,
    forward_agent: Option<bool>,
) -> Result<(), CommandError> {
    tokio::task::spawn_blocking(move || {
        let (db, config) = open_db_and_config()?;

        let default_u = config.default_user.clone();
        let default_p = config.default_port;
        let default_k = config.use_kerberos_by_default;

        let user = user.unwrap_or(default_u);
        validate_connection_fields(
            &name,
            &host,
            &user,
            bastion.as_deref(),
            bastion_user.as_deref(),
            key_path.as_deref(),
        )?;

        let mut connection = Connection {
            bastion,
            bastion_user,
            use_kerberos: kerberos.unwrap_or(default_k),
            key_path,
            ..Connection::new(name, host, user, port.unwrap_or(default_p))
        };

        connection.forward_agent = forward_agent.unwrap_or(false);
        for tag in tags {
            connection.add_tag(tag);
        }

        db.add_connection(&connection).map_err(CommandError::from)
    })
    .await
    .map_err(|e| CommandError::from(format!("Background task failed: {e}")))?
}

#[tauri::command]
#[expect(
    clippy::too_many_arguments,
    reason = "tauri command arguments map 1:1 to frontend invoke fields"
)]
pub async fn edit_connection(
    id: String,
    name: String,
    host: String,
    user: String,
    port: u16,
    kerberos: bool,
    bastion: Option<String>,
    bastion_user: Option<String>,
    key_path: Option<String>,
    tags: Vec<String>,
    forward_agent: Option<bool>,
) -> Result<(), CommandError> {
    tokio::task::spawn_blocking(move || {
        let (db, config) = open_db_and_config()?;

        let uuid = Uuid::parse_str(&id)?;

        let existing = db
            .connection(&id)?
            .ok_or_else(|| format!("Connection '{}' not found", id))?;

        if existing.id != uuid {
            return Err("Connection id mismatch.".into());
        }
        let old_route = RouteValues::of(&existing);

        validate_connection_fields(
            &name,
            &host,
            &user,
            bastion.as_deref(),
            bastion_user.as_deref(),
            key_path.as_deref(),
        )?;

        let mut connection = Connection {
            id: uuid,
            name,
            host,
            user,
            port,
            bastion,
            bastion_user,
            use_kerberos: kerberos,
            key_path,
            created_at: existing.created_at,
            last_used: existing.last_used,
            tags: Vec::new(),
            aliases: existing.aliases,
            source_id: existing.source_id,
            external_id: existing.external_id,
            stale_since: existing.stale_since,
            forward_agent: forward_agent.unwrap_or(existing.forward_agent),
            pending_change: existing.pending_change,
        };

        for tag in tags {
            connection.add_tag(tag);
        }

        let new_route = RouteValues::of(&connection);
        db.update_connection(&connection)
            .map_err(CommandError::from)?;
        if old_route != new_route
            && let Err(e) =
                bayesian_ssh::services::credentials::CredentialStore::new(&config).remove(uuid)
        {
            eprintln!(
                "Failed to remove stored credential for '{}': {e}",
                existing.name
            );
        }
        Ok(())
    })
    .await
    .map_err(|e| CommandError::from(format!("Background task failed: {e}")))?
}

/// Clear the route change a team sync made to a connection, after the user
/// has seen it in the confirmation dialog.
#[tauri::command]
pub async fn confirm_connection_change(id_or_name: String) -> Result<(), CommandError> {
    tokio::task::spawn_blocking(move || {
        let (db, config) = open_db_and_config()?;
        let connection = db
            .connection(&id_or_name)?
            .ok_or_else(|| format!("Connection '{}' not found", id_or_name))?;
        db.clear_pending_change(&connection.id)
            .map_err(CommandError::from)?;
        if let Err(e) =
            bayesian_ssh::services::credentials::CredentialStore::new(&config).remove(connection.id)
        {
            eprintln!(
                "Failed to remove stored credential for '{}': {e}",
                connection.name
            );
        }
        Ok(())
    })
    .await
    .map_err(|e| CommandError::from(format!("Background task failed: {e}")))?
}

#[tauri::command]
pub async fn remove_connection(id_or_name: String) -> Result<(), CommandError> {
    tokio::task::spawn_blocking(move || {
        let (db, config) = open_db_and_config()?;
        let existing = db.connection(&id_or_name)?;
        let removed = db.remove_connection(&id_or_name)?;
        if removed
            && let Some(connection) = existing
            && let Err(e) = bayesian_ssh::services::credentials::CredentialStore::new(&config)
                .remove(connection.id)
        {
            eprintln!(
                "Failed to remove stored credential for '{}': {e}",
                connection.name
            );
        }
        Ok(())
    })
    .await
    .map_err(|e| CommandError::from(format!("Background task failed: {e}")))?
}

#[derive(serde::Serialize, Clone, Debug)]
pub struct BatchExecHostResult {
    pub connection_id: String,
    pub name: String,
    pub host: String,
    pub user: String,
    pub is_production: bool,
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
    pub success: bool,
    pub duration_ms: u64,
}

#[tauri::command]
pub async fn run_batch_command(
    connection_ids: Vec<String>,
    command: String,
    dry_run: bool,
    timeout_secs: Option<u64>,
) -> Result<Vec<BatchExecHostResult>, CommandError> {
    if command.trim().is_empty() {
        return Err("Command cannot be empty".into());
    }

    let (config, targets) = tokio::task::spawn_blocking(move || -> Result<_, CommandError> {
        let (db, config) = open_db_and_config()?;
        let all_conns = db.list_connections(None, false)?;

        let targets: Vec<Connection> = all_conns
            .into_iter()
            .filter(|c| {
                connection_ids.contains(&c.id.to_string()) || connection_ids.contains(&c.name)
            })
            .collect();

        if targets.is_empty() {
            return Err("No valid target connections selected".into());
        }
        Ok((config, targets))
    })
    .await
    .map_err(|e| CommandError::from(format!("Background task failed: {e}")))??;

    let timeout_duration = std::time::Duration::from_secs(timeout_secs.unwrap_or(10));

    if dry_run {
        let results = targets
            .into_iter()
            .map(|conn| {
                let is_prod = conn.name.to_lowercase().contains("prod")
                    || conn.tags.iter().any(|t| t.to_lowercase().contains("prod"));
                let stdout_msg = format!(
                    "[DRY RUN PREVIEW] Would execute '{}' on {}@{}",
                    command, conn.user, conn.host
                );
                BatchExecHostResult {
                    connection_id: conn.id.to_string(),
                    name: conn.name,
                    host: conn.host,
                    user: conn.user,
                    is_production: is_prod,
                    stdout: stdout_msg,
                    stderr: String::new(),
                    exit_code: 0,
                    success: true,
                    duration_ms: 0,
                }
            })
            .collect();
        return Ok(results);
    }

    // A team sync may have redirected a host since the selection was made.
    if let Some(changed) = targets.iter().find(|c| c.pending_change.is_some()) {
        return Err(bayesian_ssh::services::pending::refusal(changed).into());
    }

    let conn_lookup: HashMap<String, Connection> = targets
        .iter()
        .map(|c| (c.id.to_string(), c.clone()))
        .collect();

    // Bound concurrency so a large
    // selection does not fork one ssh process per host all at once.
    const MAX_CONCURRENCY: usize = 16;
    let semaphore = std::sync::Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENCY));

    let mut tasks = Vec::new();
    for conn in targets {
        let cfg_clone = config.clone();
        let cmd_clone = command.clone();
        let timeout_dur = timeout_duration;
        let semaphore = std::sync::Arc::clone(&semaphore);

        tasks.push(tokio::spawn(async move {
            let _permit = semaphore.acquire_owned().await;
            let is_prod = conn.name.to_lowercase().contains("prod")
                || conn.tags.iter().any(|t| t.to_lowercase().contains("prod"));

            let start = std::time::Instant::now();
            let conn_for_ref = conn.clone();
            let conn_for_closure = conn.clone();
            let cmd_for_exec = cmd_clone.clone();

            let exec_future = bayesian_ssh::services::transport::execute_with_fallback(
                &conn_for_ref,
                &cfg_clone,
                move |transport| {
                    let c = conn_for_closure.clone();
                    let cm = cmd_for_exec.clone();
                    Box::pin(async move { transport.exec(&c, &cm).await })
                },
            );

            match tokio::time::timeout(timeout_dur, exec_future).await {
                Ok(Ok(output)) => {
                    let duration = start.elapsed().as_millis() as u64;
                    BatchExecHostResult {
                        connection_id: conn.id.to_string(),
                        name: conn.name,
                        host: conn.host,
                        user: conn.user,
                        is_production: is_prod,
                        stdout: String::from_utf8_lossy(&output.stdout).to_string(),
                        stderr: String::from_utf8_lossy(&output.stderr).to_string(),
                        exit_code: output.exit_code,
                        success: output.exit_code == 0,
                        duration_ms: duration,
                    }
                }
                Ok(Err(e)) => {
                    let duration = start.elapsed().as_millis() as u64;
                    BatchExecHostResult {
                        connection_id: conn.id.to_string(),
                        name: conn.name,
                        host: conn.host,
                        user: conn.user,
                        is_production: is_prod,
                        stdout: String::new(),
                        stderr: format!("Execution failed: {}", e),
                        exit_code: -1,
                        success: false,
                        duration_ms: duration,
                    }
                }
                Err(_) => {
                    let duration = start.elapsed().as_millis() as u64;
                    BatchExecHostResult {
                        connection_id: conn.id.to_string(),
                        name: conn.name,
                        host: conn.host,
                        user: conn.user,
                        is_production: is_prod,
                        stdout: String::new(),
                        stderr: format!("Execution timed out after {}s", timeout_dur.as_secs()),
                        exit_code: -1,
                        success: false,
                        duration_ms: duration,
                    }
                }
            }
        }));
    }

    let mut results = Vec::new();
    for task in tasks {
        if let Ok(res) = task.await {
            results.push(res);
        }
    }

    let results_for_db = results.clone();
    let _ = tokio::task::spawn_blocking(move || {
        let Ok((db, _)) = open_db_and_config() else {
            return;
        };
        for res in &results_for_db {
            if let Some(conn) = conn_lookup.get(&res.connection_id) {
                let now = Utc::now();
                let started_at = now - chrono::Duration::milliseconds(res.duration_ms as i64);
                let session = Session {
                    id: Uuid::new_v4(),
                    connection: conn.clone(),
                    transport: Some("batch-command".to_string()),
                    started_at,
                    ended_at: Some(now),
                    status: SessionStatus::Terminated,
                    pid: None,
                    exit_code: Some(res.exit_code),
                    recording_path: None,
                    context: Default::default(),
                };
                let _ = db.add_session(&session);
            }
        }
    })
    .await;

    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bayesian_ssh::config::AppConfig;
    use bayesian_ssh::database::{Database, RankContext};
    use bayesian_ssh::models::SessionContext;

    fn test_db_and_config() -> (tempfile::TempDir, Database, AppConfig) {
        let dir = tempfile::tempdir().unwrap();
        let config = AppConfig {
            database_path: dir.path().join("bssh-test.sqlite"),
            ..Default::default()
        };
        let db = Database::new(&config).unwrap();
        (dir, db, config)
    }

    fn seed_session(db: &Database, conn: &Connection, ctx: SessionContext, exit_code: Option<i32>) {
        let now = Utc::now();
        let session = Session {
            id: Uuid::new_v4(),
            connection: conn.clone(),
            transport: Some("native".to_string()),
            started_at: now - chrono::Duration::minutes(5),
            ended_at: Some(now - chrono::Duration::minutes(1)),
            status: SessionStatus::Terminated,
            pid: None,
            exit_code,
            recording_path: None,
            context: ctx,
        };
        db.add_session(&session).unwrap();
    }

    #[test]
    fn explain_connection_rank_returns_exact_breakdown_context_and_query_likelihood() {
        let (_dir, db, config) = test_db_and_config();

        let mut prod = Connection::new("prod-api".into(), "10.0.4.12".into(), "deploy".into(), 22);
        prod.last_used = Some(Utc::now() - chrono::Duration::minutes(2));
        let mut staging = Connection::new(
            "staging-web".into(),
            "10.0.4.20".into(),
            "ubuntu".into(),
            22,
        );
        staging.last_used = Some(Utc::now() - chrono::Duration::hours(12));

        db.add_connection(&prod).unwrap();
        db.add_connection(&staging).unwrap();

        let prev_id = staging.id;
        for _ in 0..4 {
            seed_session(
                &db,
                &prod,
                SessionContext {
                    cwd: Some("/home/me/work/api".into()),
                    git_root: Some("/home/me/work/api".into()),
                    git_branch: Some("main".into()),
                    prev_connection_id: Some(prev_id),
                    local_hour: Some(14),
                    local_weekday: Some(2),
                    network_context: Some("net:tailscale0".into()),
                },
                Some(0),
            );
        }

        for _ in 0..2 {
            seed_session(
                &db,
                &staging,
                SessionContext {
                    cwd: Some("/home/me/work/other".into()),
                    git_root: Some("/home/me/work/other".into()),
                    git_branch: Some("develop".into()),
                    prev_connection_id: None,
                    local_hour: Some(3),
                    local_weekday: Some(6),
                    network_context: Some("net:eth0".into()),
                },
                Some(0),
            );
        }

        let captured = RankContext {
            cwd: Some("/home/me/work/api".into()),
            git_root: Some("/home/me/work/api".into()),
            git_branch: Some("main".into()),
            hour: Some(14),
            weekday: Some(2),
            prev_connection_id: Some(prev_id),
            network_context: Some("net:tailscale0".into()),
        };

        let dto = build_rank_explanation(&db, &config, "prod-api", None, captured.clone()).unwrap();
        assert_eq!(dto.connection_id, prod.id.to_string());
        assert_eq!(dto.connection_name, "prod-api");
        assert_eq!(dto.rank, 1);
        assert_eq!(dto.total_connections, 2);
        assert_eq!(dto.query, None);
        assert!(dto.prediction_enabled);
        assert_eq!(dto.prev_connection_name.as_deref(), Some("staging-web"));
        assert_eq!(dto.breakdown.total_w, 4);
        assert_eq!(dto.breakdown.repo_hits, 4);
        assert_eq!(dto.breakdown.branch_hits, 4);
        assert_eq!(dto.breakdown.hour_hits, 4);
        assert_eq!(dto.breakdown.weekday_hits, 4);
        assert_eq!(dto.breakdown.after_prev_hits, 4);
        assert_eq!(dto.breakdown.network_hits, 4);
        assert!(dto.breakdown.context_factor > 1.0);
        assert!((dto.breakdown.likelihood - 1.0).abs() < f64::EPSILON);
        assert!((dto.score - dto.breakdown.score()).abs() < 1e-9);
        assert_eq!(dto.context.git_root.as_deref(), Some("/home/me/work/api"));
        assert_eq!(dto.context.git_branch.as_deref(), Some("main"));
        assert_eq!(
            dto.context.network_context.as_deref(),
            Some("net:tailscale0")
        );

        // With a query matching staging-web, staging-web carries a much higher
        // match likelihood than prod-api under any context, and outranks
        // prod-api when context is neutral.
        let staging_q = build_rank_explanation(
            &db,
            &config,
            &staging.id.to_string(),
            Some("staging"),
            captured.clone(),
        )
        .unwrap();
        let prod_q = build_rank_explanation(
            &db,
            &config,
            &prod.id.to_string(),
            Some("staging"),
            captured,
        )
        .unwrap();
        assert_eq!(staging_q.query.as_deref(), Some("staging"));
        assert!(staging_q.breakdown.likelihood > prod_q.breakdown.likelihood);

        let staging_neutral = build_rank_explanation(
            &db,
            &config,
            &staging.id.to_string(),
            Some("staging"),
            RankContext::default(),
        )
        .unwrap();
        assert_eq!(staging_neutral.rank, 1);
    }

    #[test]
    fn explain_connection_rank_respects_disabled_prediction_and_errors_on_unknown() {
        let (_dir, db, mut config) = test_db_and_config();
        config.prediction.enabled = false;

        let conn = Connection::new("solo".into(), "10.0.0.9".into(), "root".into(), 22);
        db.add_connection(&conn).unwrap();

        let captured = RankContext {
            hour: Some(9),
            weekday: Some(1),
            ..RankContext::default()
        };
        let dto = build_rank_explanation(&db, &config, "solo", None, captured).unwrap();
        assert!(!dto.prediction_enabled);
        assert_eq!(dto.breakdown.repo, None);
        assert_eq!(dto.breakdown.hour, None);
        assert_eq!(dto.breakdown.after_prev, None);
        assert!((dto.breakdown.context_factor - 1.0).abs() < f64::EPSILON);

        let err =
            build_rank_explanation(&db, &config, "does-not-exist", None, RankContext::default());
        assert!(err.is_err());
    }
}
