use super::aggregates::{GlobalTotals, SessionAggregate};
use super::{FeatureCounts, RankContext, ScoreBreakdown, context_factor};
use crate::database::Database;
use crate::database::search::query::PreparedQuery;
use crate::models::Connection;
use chrono::{DateTime, Utc};

/// Inputs to [`Database::calculate_bayesian_score`]. The lowercase name and
/// host are precomputed by the caller so scoring doesn't re-lowercase or
/// re-read the clock per candidate.
pub(super) struct ScoreInput<'a> {
    pub(super) connection: &'a Connection,
    pub(super) query: &'a PreparedQuery,
    pub(super) name_lower: &'a str,
    pub(super) host_lower: &'a str,
    pub(super) aggregate: Option<SessionAggregate>,
    pub(super) ctx: Option<&'a RankContext>,
    pub(super) totals: GlobalTotals,
    pub(super) now: DateTime<Utc>,
}

impl Database {
    /// Bayesian-inspired scoring: prior (frequency) × likelihood (match
    /// quality) × recency (temporal decay) × success × context factor.
    pub(super) fn calculate_bayesian_score(&self, input: &ScoreInput<'_>) -> ScoreBreakdown {
        // Total session count across all connections is used as a
        // smoothing constant. We use a small fixed denominator so the
        // prior remains stable for new connections.
        let total_connections: f64 = 1.0;
        let agg = input.aggregate.unwrap_or_default();
        let prior = if total_connections > 0.0 {
            (agg.total as f64 + 1.0) / (total_connections + 10.0) // Laplace smoothing
        } else {
            0.1
        };

        let likelihood = self.calculate_match_likelihood(
            input.connection,
            input.query,
            input.name_lower,
            input.host_lower,
        );
        let recency = self.calculate_recency_factor(input.connection, input.now);
        let success_rate = if agg.total > 0 {
            agg.successes as f64 / agg.total as f64
        } else {
            0.8
        };
        let success = 0.5 + success_rate * 0.5;

        let features = [
            input
                .ctx
                .and_then(|c| c.git_root.as_ref().or(c.cwd.as_ref()))
                .map(|_| FeatureCounts {
                    hits: agg.repo_hits,
                    global: input.totals.n_repo,
                }),
            input
                .ctx
                .and_then(|c| c.git_branch.as_ref())
                .map(|_| FeatureCounts {
                    hits: agg.branch_hits,
                    global: input.totals.n_branch,
                }),
            input.ctx.and_then(|c| c.hour).map(|_| FeatureCounts {
                hits: agg.hour_hits,
                global: input.totals.n_hour,
            }),
            input.ctx.and_then(|c| c.weekday).map(|_| FeatureCounts {
                hits: agg.weekday_hits,
                global: input.totals.n_weekday,
            }),
            input
                .ctx
                .and_then(|c| c.prev_connection_id)
                .map(|_| FeatureCounts {
                    hits: agg.after_prev_hits,
                    global: input.totals.n_prev,
                }),
            input
                .ctx
                .and_then(|c| c.network_context.as_ref())
                .map(|_| FeatureCounts {
                    hits: agg.network_hits,
                    global: input.totals.n_network,
                }),
        ];
        let (ctx_factor, [repo, branch, hour, weekday, after_prev, network]) =
            context_factor(&features, agg.total_w, input.totals.n);

        ScoreBreakdown {
            prior,
            likelihood,
            recency,
            success,
            repo,
            branch,
            hour,
            weekday,
            after_prev,
            network,
            context_factor: ctx_factor,
            repo_hits: agg.repo_hits,
            branch_hits: agg.branch_hits,
            hour_hits: agg.hour_hits,
            weekday_hits: agg.weekday_hits,
            after_prev_hits: agg.after_prev_hits,
            network_hits: agg.network_hits,
            total_w: agg.total_w,
        }
    }

    fn calculate_match_likelihood(
        &self,
        connection: &Connection,
        query: &PreparedQuery,
        name_lower: &str,
        host_lower: &str,
    ) -> f64 {
        let query_lower = query.lower.as_str();
        if query_lower.is_empty() || name_lower == query_lower {
            return 1.0;
        }
        if name_lower.starts_with(query_lower) {
            return 0.9;
        }

        let words: Vec<&str> = name_lower.split(['-', '_', '.', ' ']).collect();
        for word in &words {
            if *word == query_lower {
                return 0.85;
            }
            if word.starts_with(query_lower) {
                return 0.75;
            }
        }

        if name_lower.contains(query_lower) {
            return 0.6;
        }

        if name_lower.contains(['-', '_', '.']) {
            let normalized_name: String = name_lower
                .chars()
                .filter(|&c| !matches!(c, '-' | '_' | '.'))
                .collect();
            if normalized_name.contains(query.normalized.as_str()) {
                return 0.5;
            }
        } else if name_lower.contains(query.normalized.as_str()) {
            return 0.5;
        }

        if host_lower.contains(query_lower) {
            return 0.4;
        }

        for tag in &connection.tags {
            if tag.to_lowercase().contains(query_lower) {
                return 0.45;
            }
        }

        if query_lower.len() >= 2 && words.len() > 1 {
            let acronym: String = words.iter().filter_map(|w| w.chars().next()).collect();
            if acronym.contains(query_lower) {
                return 0.35;
            }
        }

        if self.matches_prepared_patterns(query, name_lower) {
            return 0.2;
        }
        0.1
    }

    fn calculate_recency_factor(&self, connection: &Connection, now: DateTime<Utc>) -> f64 {
        if let Some(last_used) = connection.last_used {
            let hours_since_used = now.signed_duration_since(last_used).num_hours() as f64;
            let lambda = 0.005;
            let decay = (-lambda * hours_since_used).exp();
            decay.max(0.1)
        } else {
            0.3
        }
    }

    pub(super) fn calculate_relevance_score(
        &self,
        connection: &Connection,
        query: &PreparedQuery,
        name_lower: &str,
        host_lower: &str,
        now: DateTime<Utc>,
    ) -> f64 {
        let query_lower = query.lower.as_str();
        let mut score = 0.0;

        if name_lower == query_lower {
            score += 100.0;
        }
        if name_lower.starts_with(query_lower) {
            score += 50.0;
        }
        if name_lower.contains(query_lower) {
            score += 25.0;
        }
        if self.matches_prepared_patterns(query, name_lower) {
            score += 15.0;
        }
        if host_lower.contains(query_lower) {
            score += 15.0;
        }
        for tag in &connection.tags {
            if tag.to_lowercase().contains(query_lower) {
                score += 20.0;
                break;
            }
        }

        if let Some(last_used) = connection.last_used {
            let hours_since_used = now.signed_duration_since(last_used).num_hours();

            if hours_since_used < 24 {
                score += 30.0;
            } else if hours_since_used < 168 {
                score += 15.0;
            } else if hours_since_used < 720 {
                score += 5.0;
            }
        }

        score
    }
}
