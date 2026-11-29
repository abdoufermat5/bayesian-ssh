use super::{RankContext, neighbour_hours};
use crate::database::Database;
use crate::models::Connection;
use chrono::{Duration, Utc};
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct SessionAggregate {
    pub(super) total: i64,
    pub(super) successes: i64,
    pub(super) total_w: i64,
    pub(super) repo_hits: i64,
    pub(super) branch_hits: i64,
    pub(super) hour_hits: i64,
    pub(super) weekday_hits: i64,
    pub(super) after_prev_hits: i64,
    pub(super) network_hits: i64,
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct GlobalTotals {
    pub(super) n: i64,
    pub(super) n_repo: i64,
    pub(super) n_branch: i64,
    pub(super) n_hour: i64,
    pub(super) n_weekday: i64,
    pub(super) n_prev: i64,
    pub(super) n_network: i64,
}

impl Database {
    pub(super) fn window_cutoff_rfc3339(&self) -> String {
        let days = i64::from(self.window_days.max(1));
        Utc::now()
            .checked_sub_signed(Duration::days(days))
            .unwrap_or_else(Utc::now)
            .to_rfc3339()
    }

    /// Fetch all-time `(total, successes)` and windowed context hit counts for a
    /// set of connection IDs in a single `GROUP BY` query.
    pub(super) fn session_aggregates(
        &self,
        connections: &[(Connection, String, String)],
        ctx: Option<&RankContext>,
        cutoff: &str,
    ) -> HashMap<Uuid, SessionAggregate> {
        let mut out = HashMap::new();
        if connections.is_empty() {
            return out;
        }
        let ids: Vec<String> = connections
            .iter()
            .map(|(c, _, _)| c.id.to_string())
            .collect();
        let git_root: Option<&str> = ctx.and_then(|c| c.git_root.as_deref());
        let cwd_fallback: Option<&str> = if git_root.is_none() {
            ctx.and_then(|c| c.cwd.as_deref())
        } else {
            None
        };
        let git_branch: Option<&str> = ctx.and_then(|c| c.git_branch.as_deref());
        let [h0, h1, h2] = neighbour_hours(ctx.and_then(|c| c.hour));
        let weekday: i64 = ctx.and_then(|c| c.weekday).map(i64::from).unwrap_or(-1);
        let prev_id: Option<String> =
            ctx.and_then(|c| c.prev_connection_id.map(|id| id.to_string()));
        let network_ctx: Option<&str> = ctx.and_then(|c| c.network_context.as_deref());

        for chunk in ids.chunks(500) {
            let placeholders = vec!["?"; chunk.len()].join(",");
            let sql = format!(
                "SELECT connection_id,
                        COUNT(*) AS total,
                        COALESCE(SUM(CASE WHEN exit_code = 0 OR exit_code IS NULL THEN 1 ELSE 0 END), 0) AS successes,
                        COALESCE(SUM(CASE WHEN started_at >= ? THEN 1 ELSE 0 END), 0) AS total_w,
                        COALESCE(SUM(CASE WHEN started_at >= ? AND (git_root = ? OR (? IS NOT NULL AND cwd = ?)) THEN 1 ELSE 0 END), 0) AS repo_hits,
                        COALESCE(SUM(CASE WHEN started_at >= ? AND git_branch = ? THEN 1 ELSE 0 END), 0) AS branch_hits,
                        COALESCE(SUM(CASE WHEN started_at >= ? AND local_hour IN (?, ?, ?) THEN 1 ELSE 0 END), 0) AS hour_hits,
                        COALESCE(SUM(CASE WHEN started_at >= ? AND local_weekday = ? THEN 1 ELSE 0 END), 0) AS weekday_hits,
                        COALESCE(SUM(CASE WHEN started_at >= ? AND prev_connection_id = ? THEN 1 ELSE 0 END), 0) AS after_prev_hits,
                        COALESCE(SUM(CASE WHEN started_at >= ? AND network_context = ? THEN 1 ELSE 0 END), 0) AS network_hits
                 FROM sessions
                 WHERE connection_id IN ({placeholders})
                 GROUP BY connection_id"
            );

            let mut sql_params: Vec<&dyn rusqlite::ToSql> = vec![
                &cutoff,
                &cutoff,
                &git_root,
                &cwd_fallback,
                &cwd_fallback,
                &cutoff,
                &git_branch,
                &cutoff,
                &h0,
                &h1,
                &h2,
                &cutoff,
                &weekday,
                &cutoff,
                &prev_id,
                &cutoff,
                &network_ctx,
            ];
            for id in chunk {
                sql_params.push(id as &dyn rusqlite::ToSql);
            }

            let mut stmt = match self.conn.prepare(&sql) {
                Ok(s) => s,
                Err(e) => {
                    tracing::warn!("Failed to prepare session_aggregates query: {e}");
                    return out;
                }
            };
            let mut rows = match stmt.query(rusqlite::params_from_iter(sql_params.iter())) {
                Ok(r) => r,
                Err(e) => {
                    tracing::warn!("Failed to query session_aggregates: {e}");
                    return out;
                }
            };
            while let Ok(Some(row)) = rows.next() {
                let conn_id_str: String = row.get(0).unwrap_or_default();
                if let Ok(conn_id) = Uuid::parse_str(&conn_id_str) {
                    out.insert(
                        conn_id,
                        SessionAggregate {
                            total: row.get(1).unwrap_or(0),
                            successes: row.get(2).unwrap_or(0),
                            total_w: row.get(3).unwrap_or(0),
                            repo_hits: row.get(4).unwrap_or(0),
                            branch_hits: row.get(5).unwrap_or(0),
                            hour_hits: row.get(6).unwrap_or(0),
                            weekday_hits: row.get(7).unwrap_or(0),
                            after_prev_hits: row.get(8).unwrap_or(0),
                            network_hits: row.get(9).unwrap_or(0),
                        },
                    );
                }
            }
        }
        out
    }

    /// Fetch global session totals over the window in one query.
    pub(super) fn global_window_totals(
        &self,
        ctx: Option<&RankContext>,
        cutoff: &str,
    ) -> GlobalTotals {
        let Some(ctx) = ctx else {
            return GlobalTotals::default();
        };
        let git_root: Option<&str> = ctx.git_root.as_deref();
        let cwd_fallback: Option<&str> = if git_root.is_none() {
            ctx.cwd.as_deref()
        } else {
            None
        };
        let git_branch: Option<&str> = ctx.git_branch.as_deref();
        let [h0, h1, h2] = neighbour_hours(ctx.hour);
        let weekday: i64 = ctx.weekday.map(i64::from).unwrap_or(-1);
        let prev_id: Option<String> = ctx.prev_connection_id.map(|id| id.to_string());
        let network_ctx: Option<&str> = ctx.network_context.as_deref();

        self.conn
            .query_row(
                "SELECT COUNT(*) AS n,
                        COALESCE(SUM(CASE WHEN git_root = ? OR (? IS NOT NULL AND cwd = ?) THEN 1 ELSE 0 END), 0) AS n_repo,
                        COALESCE(SUM(CASE WHEN git_branch = ? THEN 1 ELSE 0 END), 0) AS n_branch,
                        COALESCE(SUM(CASE WHEN local_hour IN (?, ?, ?) THEN 1 ELSE 0 END), 0) AS n_hour,
                        COALESCE(SUM(CASE WHEN local_weekday = ? THEN 1 ELSE 0 END), 0) AS n_weekday,
                        COALESCE(SUM(CASE WHEN prev_connection_id = ? THEN 1 ELSE 0 END), 0) AS n_prev,
                        COALESCE(SUM(CASE WHEN network_context = ? THEN 1 ELSE 0 END), 0) AS n_network
                 FROM sessions
                 WHERE started_at >= ? AND connection_id IS NOT NULL",
                rusqlite::params![
                    git_root,
                    cwd_fallback,
                    cwd_fallback,
                    git_branch,
                    h0,
                    h1,
                    h2,
                    weekday,
                    prev_id,
                    network_ctx,
                    cutoff
                ],
                |row| {
                    Ok(GlobalTotals {
                        n: row.get(0).unwrap_or(0),
                        n_repo: row.get(1).unwrap_or(0),
                        n_branch: row.get(2).unwrap_or(0),
                        n_hour: row.get(3).unwrap_or(0),
                        n_weekday: row.get(4).unwrap_or(0),
                        n_prev: row.get(5).unwrap_or(0),
                        n_network: row.get(6).unwrap_or(0),
                    })
                },
            )
            .unwrap_or_default()
    }
}
