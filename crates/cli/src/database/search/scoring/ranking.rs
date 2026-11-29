use super::score::ScoreInput;
use super::{Prediction, RankContext};
use crate::database::Database;
use crate::database::search::query::PreparedQuery;
use crate::models::Connection;
use anyhow::Result;
use chrono::Utc;

impl Database {
    /// Rank all non-stale connections with no query (`likelihood = 1.0`) in the given context.
    pub fn predict(&self, ctx: &RankContext, limit: usize) -> Result<Vec<Prediction>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        // Fetch non-stale rows without hydrating tags/aliases upfront; we only
        // need tags/aliases for the top `limit` winners.
        let connections: Vec<Connection> = {
            let mut stmt = self.conn.prepare(
                "SELECT id, name, host, user, port, bastion, bastion_user, use_kerberos, key_path,
                        created_at, last_used, source_id, external_id, stale_since, forward_agent, pending_change
                 FROM connections
                 WHERE stale_since IS NULL
                 ORDER BY last_used DESC NULLS LAST, name ASC",
            )?;
            let mut rows = stmt.query([])?;
            let mut out = Vec::new();
            while let Some(row) = rows.next()? {
                out.push(self.row_to_connection(row)?);
            }
            out
        };
        if connections.is_empty() {
            return Ok(Vec::new());
        }

        let indexed: Vec<(Connection, String, String)> = connections
            .into_iter()
            .map(|c| {
                let name_lower = c.name.to_lowercase();
                let host_lower = c.host.to_lowercase();
                (c, name_lower, host_lower)
            })
            .collect();

        let now = Utc::now();
        let empty_query = PreparedQuery::new("");
        let cutoff = self.window_cutoff_rfc3339();
        let aggregates = self.session_aggregates(&indexed, Some(ctx), &cutoff);
        let totals = self.global_window_totals(Some(ctx), &cutoff);

        let mut predictions: Vec<Prediction> = indexed
            .into_iter()
            .map(|(conn, name_lower, host_lower)| {
                let breakdown = self.calculate_bayesian_score(&ScoreInput {
                    connection: &conn,
                    query: &empty_query,
                    name_lower: &name_lower,
                    host_lower: &host_lower,
                    aggregate: aggregates.get(&conn.id).copied(),
                    ctx: Some(ctx),
                    totals,
                    now,
                });
                let score = breakdown.score();
                Prediction {
                    connection: conn,
                    score,
                    breakdown,
                }
            })
            .collect();

        predictions.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.connection.name.cmp(&b.connection.name))
        });
        predictions.truncate(limit);

        let ids: Vec<String> = predictions
            .iter()
            .map(|p| p.connection.id.to_string())
            .collect();
        let tag_map = self.tags_for_connections(&ids)?;
        let alias_map = self.aliases_for_connections(&ids)?;
        for (pred, id) in predictions.iter_mut().zip(&ids) {
            if let Some(tags) = tag_map.get(id) {
                pred.connection.tags = tags.clone();
            }
            if let Some(aliases) = alias_map.get(id) {
                pred.connection.aliases = aliases.clone();
            }
        }
        Ok(predictions)
    }

    /// Explain the score and rank of `connection` in `ctx` across all active connections.
    pub fn explain_connection(
        &self,
        connection: &Connection,
        ctx: &RankContext,
    ) -> Result<(Prediction, usize, usize)> {
        self.explain_connection_with_query(connection, ctx, None)
    }

    /// Explain the score and rank of `connection` in `ctx` across all active connections,
    /// optionally applying a search `query` to the match likelihood factor.
    pub fn explain_connection_with_query(
        &self,
        connection: &Connection,
        ctx: &RankContext,
        query: Option<&str>,
    ) -> Result<(Prediction, usize, usize)> {
        let trimmed_query = query.map(str::trim).filter(|q| !q.is_empty());
        let all = if let Some(q) = trimmed_query {
            self.predict_with_query(ctx, q, usize::MAX)?
        } else {
            self.predict(ctx, usize::MAX)?
        };
        if let Some(idx) = all.iter().position(|p| p.connection.id == connection.id) {
            let total = all.len();
            return Ok((all[idx].clone(), idx + 1, total));
        }

        let name_lower = connection.name.to_lowercase();
        let host_lower = connection.host.to_lowercase();
        let indexed = vec![(connection.clone(), name_lower.clone(), host_lower.clone())];
        let cutoff = self.window_cutoff_rfc3339();
        let aggregates = self.session_aggregates(&indexed, Some(ctx), &cutoff);
        let totals = self.global_window_totals(Some(ctx), &cutoff);
        let prepared_query = PreparedQuery::new(trimmed_query.unwrap_or(""));
        let breakdown = self.calculate_bayesian_score(&ScoreInput {
            connection,
            query: &prepared_query,
            name_lower: &name_lower,
            host_lower: &host_lower,
            aggregate: aggregates.get(&connection.id).copied(),
            ctx: Some(ctx),
            totals,
            now: Utc::now(),
        });
        let score = breakdown.score();
        let rank = all.iter().filter(|p| p.score > score).count() + 1;
        let total = all.len() + 1;
        Ok((
            Prediction {
                connection: connection.clone(),
                score,
                breakdown,
            },
            rank,
            total,
        ))
    }

    fn predict_with_query(
        &self,
        ctx: &RankContext,
        query: &str,
        limit: usize,
    ) -> Result<Vec<Prediction>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let connections: Vec<Connection> = {
            let mut stmt = self.conn.prepare(
                "SELECT id, name, host, user, port, bastion, bastion_user, use_kerberos, key_path,
                        created_at, last_used, source_id, external_id, stale_since, forward_agent, pending_change
                 FROM connections
                 WHERE stale_since IS NULL
                 ORDER BY last_used DESC NULLS LAST, name ASC",
            )?;
            let mut rows = stmt.query([])?;
            let mut out = Vec::new();
            while let Some(row) = rows.next()? {
                out.push(self.row_to_connection(row)?);
            }
            out
        };
        if connections.is_empty() {
            return Ok(Vec::new());
        }

        let indexed: Vec<(Connection, String, String)> = connections
            .into_iter()
            .map(|c| {
                let name_lower = c.name.to_lowercase();
                let host_lower = c.host.to_lowercase();
                (c, name_lower, host_lower)
            })
            .collect();

        let now = Utc::now();
        let prepared = PreparedQuery::new(query);
        let cutoff = self.window_cutoff_rfc3339();
        let aggregates = self.session_aggregates(&indexed, Some(ctx), &cutoff);
        let totals = self.global_window_totals(Some(ctx), &cutoff);

        let mut predictions: Vec<Prediction> = indexed
            .into_iter()
            .map(|(conn, name_lower, host_lower)| {
                let breakdown = self.calculate_bayesian_score(&ScoreInput {
                    connection: &conn,
                    query: &prepared,
                    name_lower: &name_lower,
                    host_lower: &host_lower,
                    aggregate: aggregates.get(&conn.id).copied(),
                    ctx: Some(ctx),
                    totals,
                    now,
                });
                let score = breakdown.score();
                Prediction {
                    connection: conn,
                    score,
                    breakdown,
                }
            })
            .collect();

        predictions.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.connection.name.cmp(&b.connection.name))
        });
        predictions.truncate(limit);

        let ids: Vec<String> = predictions
            .iter()
            .map(|p| p.connection.id.to_string())
            .collect();
        let tag_map = self.tags_for_connections(&ids)?;
        let alias_map = self.aliases_for_connections(&ids)?;
        for (pred, id) in predictions.iter_mut().zip(&ids) {
            if let Some(tags) = tag_map.get(id) {
                pred.connection.tags = tags.clone();
            }
            if let Some(aliases) = alias_map.get(id) {
                pred.connection.aliases = aliases.clone();
            }
        }
        Ok(predictions)
    }

    pub(in crate::database::search) fn deduplicate_and_rank(
        &self,
        connections: &mut Vec<Connection>,
        query: &str,
        mode: &str,
        ctx: Option<&RankContext>,
    ) {
        use std::collections::HashSet;

        let mut seen = HashSet::new();
        connections.retain(|conn| seen.insert(conn.id));

        let prepared = PreparedQuery::new(query);
        let now = Utc::now();

        // Precompute per-connection lowercase name AND host once.
        let indexed: Vec<(Connection, String, String)> = connections
            .drain(..)
            .map(|c| {
                let name_lower = c.name.to_lowercase();
                let host_lower = c.host.to_lowercase();
                (c, name_lower, host_lower)
            })
            .collect();

        let cutoff = self.window_cutoff_rfc3339();
        // Pull aggregate usage statistics in ONE query rather than 2*N.
        let aggregates = self.session_aggregates(&indexed, ctx, &cutoff);
        let totals = self.global_window_totals(ctx, &cutoff);

        // Precompute each candidate's score in O(N) so `sort_by` only compares f64s.
        let mut scored: Vec<(f64, Connection)> = indexed
            .into_iter()
            .map(|(conn, name_lower, host_lower)| {
                let score = if mode == "bayesian" {
                    self.calculate_bayesian_score(&ScoreInput {
                        connection: &conn,
                        query: &prepared,
                        name_lower: &name_lower,
                        host_lower: &host_lower,
                        aggregate: aggregates.get(&conn.id).copied(),
                        ctx,
                        totals,
                        now,
                    })
                    .score()
                } else {
                    self.calculate_relevance_score(&conn, &prepared, &name_lower, &host_lower, now)
                };
                (score, conn)
            })
            .collect();

        scored.sort_by(|(score_a, _), (score_b, _)| {
            score_b
                .partial_cmp(score_a)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        *connections = scored.into_iter().map(|(_, c)| c).collect();
    }
}
