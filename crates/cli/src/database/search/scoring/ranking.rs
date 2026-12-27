use super::score::ScoreInput;
use super::{Prediction, RankContext};
use crate::database::Database;
use crate::database::search::query::{PreparedQuery, as_lowercase};
use crate::models::Connection;
use anyhow::Result;
use chrono::Utc;

impl Database {
    /// Score all non-stale connections without hydrating tags/aliases.
    /// Callers sort or keep the top-K subset they actually return.
    fn rank_active_connections(
        &self,
        ctx: &RankContext,
        query: Option<&str>,
    ) -> Result<Vec<Prediction>> {
        let connections: Vec<Connection> = {
            let mut stmt = self.conn.prepare_cached(
                "SELECT id, name, host, user, port, bastion, bastion_user, use_kerberos, key_path,
                        created_at, last_used, source_id, external_id, stale_since, forward_agent,
                        pending_change, console_uri, provider_meta, local_overrides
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

        let now = Utc::now();
        let prepared = PreparedQuery::new(query.unwrap_or(""));
        let has_query = !prepared.lower.is_empty();
        let cutoff = self.window_cutoff_rfc3339();
        let aggregates = self.session_aggregates(&connections, Some(ctx), &cutoff);
        let totals = self.global_window_totals(Some(ctx), &cutoff);

        let mut name_buf = String::new();
        let mut host_buf = String::new();
        let predictions: Vec<Prediction> = connections
            .into_iter()
            .map(|conn| {
                // Skip lowercasing name/host when the query is empty (`likelihood`
                // short-circuits to 1.0 without reading them).
                let (name_lower, host_lower) = if has_query {
                    (
                        as_lowercase(&conn.name, &mut name_buf),
                        as_lowercase(&conn.host, &mut host_buf),
                    )
                } else {
                    ("", "")
                };
                let breakdown = self.calculate_bayesian_score(&ScoreInput {
                    connection: &conn,
                    query: &prepared,
                    name_lower,
                    host_lower,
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

        Ok(predictions)
    }

    fn rank_and_sort_active_connections(
        &self,
        ctx: &RankContext,
        query: Option<&str>,
    ) -> Result<Vec<Prediction>> {
        let mut predictions = self.rank_active_connections(ctx, query)?;
        sort_predictions(&mut predictions);
        Ok(predictions)
    }

    /// Rank all non-stale connections with no query (`likelihood = 1.0`) in the given context.
    pub fn predict(&self, ctx: &RankContext, limit: usize) -> Result<Vec<Prediction>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let mut predictions = self.rank_active_connections(ctx, None)?;
        if predictions.is_empty() {
            return Ok(predictions);
        }
        keep_top_predictions(&mut predictions, limit);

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
        // Rank all active connections WITHOUT fetching tags/aliases for all N hosts.
        let mut all = self.rank_and_sort_active_connections(ctx, trimmed_query)?;
        if let Some(idx) = all.iter().position(|p| p.connection.id == connection.id) {
            let total = all.len();
            let mut pred = all.swap_remove(idx);
            // Hydrate tags/aliases only for the single target connection.
            let id_str = pred.connection.id.to_string();
            pred.connection.tags = self.tags_for_connection(&id_str)?;
            pred.connection.aliases = self.aliases_for_connection(&id_str)?;
            return Ok((pred, idx + 1, total));
        }

        let single = std::slice::from_ref(connection);
        let cutoff = self.window_cutoff_rfc3339();
        let aggregates = self.session_aggregates(single, Some(ctx), &cutoff);
        let totals = self.global_window_totals(Some(ctx), &cutoff);
        let prepared_query = PreparedQuery::new(trimmed_query.unwrap_or(""));
        let mut name_buf = String::new();
        let mut host_buf = String::new();
        let (name_lower, host_lower) = if !prepared_query.lower.is_empty() {
            (
                as_lowercase(&connection.name, &mut name_buf),
                as_lowercase(&connection.host, &mut host_buf),
            )
        } else {
            ("", "")
        };
        let breakdown = self.calculate_bayesian_score(&ScoreInput {
            connection,
            query: &prepared_query,
            name_lower,
            host_lower,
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
        let has_query = !prepared.lower.is_empty();
        let now = Utc::now();

        let cutoff = self.window_cutoff_rfc3339();
        // Pull aggregate usage statistics in ONE query rather than 2*N.
        let aggregates = self.session_aggregates(connections, ctx, &cutoff);
        let totals = self.global_window_totals(ctx, &cutoff);

        // Precompute each candidate's score in O(N) so `sort_by` only compares f64s.
        let mut name_buf = String::new();
        let mut host_buf = String::new();
        let mut scored: Vec<(f64, Connection)> = connections
            .drain(..)
            .map(|conn| {
                let (name_lower, host_lower) = if has_query || mode != "bayesian" {
                    (
                        as_lowercase(&conn.name, &mut name_buf),
                        as_lowercase(&conn.host, &mut host_buf),
                    )
                } else {
                    ("", "")
                };
                let score = if mode == "bayesian" {
                    self.calculate_bayesian_score(&ScoreInput {
                        connection: &conn,
                        query: &prepared,
                        name_lower,
                        host_lower,
                        aggregate: aggregates.get(&conn.id).copied(),
                        ctx,
                        totals,
                        now,
                    })
                    .score()
                } else {
                    self.calculate_relevance_score(&conn, &prepared, name_lower, host_lower, now)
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

fn prediction_order(a: &Prediction, b: &Prediction) -> std::cmp::Ordering {
    b.score
        .partial_cmp(&a.score)
        .unwrap_or(std::cmp::Ordering::Equal)
        .then_with(|| a.connection.name.cmp(&b.connection.name))
}

fn sort_predictions(predictions: &mut [Prediction]) {
    predictions.sort_by(prediction_order);
}

/// Keep the `limit` highest-ranked predictions without fully sorting the rest.
fn keep_top_predictions(predictions: &mut Vec<Prediction>, limit: usize) {
    if limit == 0 {
        predictions.clear();
        return;
    }
    if predictions.len() > limit {
        predictions.select_nth_unstable_by(limit - 1, prediction_order);
        predictions.truncate(limit);
    }
    sort_predictions(predictions);
}
