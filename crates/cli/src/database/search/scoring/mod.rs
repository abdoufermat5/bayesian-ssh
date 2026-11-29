mod aggregates;
mod ranking;
mod score;
#[cfg(test)]
mod tests;

use crate::config::AppConfig;
use crate::database::Database;
use crate::models::Connection;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Launch context used at query time for predictive ranking.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RankContext {
    #[serde(default)]
    pub cwd: Option<String>,
    pub git_root: Option<String>,
    #[serde(default)]
    pub git_branch: Option<String>,
    pub hour: Option<u8>,
    #[serde(default)]
    pub weekday: Option<u8>,
    pub prev_connection_id: Option<Uuid>,
    #[serde(default)]
    pub network_context: Option<String>,
}

impl RankContext {
    pub fn current(db: &Database, cfg: &AppConfig) -> Self {
        let ctx = crate::services::context::capture(db, cfg);
        Self {
            cwd: ctx.cwd,
            git_root: ctx.git_root,
            git_branch: ctx.git_branch,
            hour: ctx.local_hour,
            weekday: ctx.local_weekday,
            prev_connection_id: ctx.prev_connection_id,
            network_context: ctx.network_context,
        }
    }

    pub fn current_without_cwd(db: &Database) -> Self {
        let ctx = crate::services::context::capture_without_cwd(db);
        Self {
            cwd: None,
            git_root: None,
            git_branch: None,
            hour: ctx.local_hour,
            weekday: ctx.local_weekday,
            prev_connection_id: ctx.prev_connection_id,
            network_context: ctx.network_context,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Prediction {
    pub connection: Connection,
    pub score: f64,
    pub breakdown: ScoreBreakdown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScoreBreakdown {
    pub prior: f64,
    pub likelihood: f64,
    pub recency: f64,
    pub success: f64,
    pub repo: Option<f64>,
    #[serde(default)]
    pub branch: Option<f64>,
    pub hour: Option<f64>,
    #[serde(default)]
    pub weekday: Option<f64>,
    pub after_prev: Option<f64>,
    #[serde(default)]
    pub network: Option<f64>,
    pub context_factor: f64,
    pub repo_hits: i64,
    #[serde(default)]
    pub branch_hits: i64,
    pub hour_hits: i64,
    #[serde(default)]
    pub weekday_hits: i64,
    pub after_prev_hits: i64,
    #[serde(default)]
    pub network_hits: i64,
    pub total_w: i64,
}

impl ScoreBreakdown {
    pub fn score(&self) -> f64 {
        self.prior * self.likelihood * self.recency * self.success * self.context_factor
    }
}

impl Prediction {
    /// Build a one-line human-readable reason from the strongest context feature,
    /// falling back to usage count and recency when no context feature applies.
    pub fn format_reason(&self, ctx: &RankContext, prev_name: Option<&str>) -> String {
        let b = &self.breakdown;
        let mut best: Option<(&str, f64)> = None;
        for (name, lr_opt, hits) in [
            ("repo", b.repo, b.repo_hits),
            ("branch", b.branch, b.branch_hits),
            ("network", b.network, b.network_hits),
            ("after_prev", b.after_prev, b.after_prev_hits),
            ("hour", b.hour, b.hour_hits),
            ("weekday", b.weekday, b.weekday_hits),
        ] {
            if let Some(lr) = lr_opt
                && lr > 1.0
                && hits > 0
                && best.is_none_or(|(_, best_lr)| lr > best_lr)
            {
                best = Some((name, lr));
            }
        }

        if let Some((feature, _)) = best {
            match feature {
                "repo" => {
                    if let Some(ref root) = ctx.git_root {
                        let abbr = crate::services::context::abbreviate_home(root);
                        return format!(
                            "{}/{} of your sessions from {abbr}",
                            b.repo_hits, b.total_w
                        );
                    }
                    if let Some(ref cwd) = ctx.cwd {
                        let abbr = crate::services::context::abbreviate_home(cwd);
                        return format!(
                            "{}/{} of your sessions from {abbr}",
                            b.repo_hits, b.total_w
                        );
                    }
                }
                "branch" => {
                    if let Some(ref br) = ctx.git_branch {
                        return format!(
                            "{}/{} of your sessions on branch {br}",
                            b.branch_hits, b.total_w
                        );
                    }
                }
                "network" => {
                    if let Some(ref net) = ctx.network_context {
                        return format!(
                            "{}/{} of your sessions on {net}",
                            b.network_hits, b.total_w
                        );
                    }
                }
                "after_prev" => {
                    if let Some(prev) = prev_name {
                        return format!("usually opened right after {prev}");
                    }
                }
                "hour" => {
                    if let Some(h) = ctx.hour {
                        return format!("used often around {h:02}:00");
                    }
                }
                "weekday" => {
                    if let Some(d) = ctx.weekday {
                        return format!("used often on {}", weekday_name(d));
                    }
                }
                _ => {}
            }
        }

        let times_word = if b.total_w == 1 { "time" } else { "times" };
        match (b.total_w > 0, self.connection.last_used) {
            (true, Some(last)) => format!(
                "used {} {}, last {}",
                b.total_w,
                times_word,
                crate::cli::utils::format_duration(last)
            ),
            (true, None) => format!("used {} {}", b.total_w, times_word),
            (false, Some(last)) => format!("last {}", crate::cli::utils::format_duration(last)),
            (false, None) => "never used".to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct FeatureCounts {
    pub hits: i64,
    pub global: i64,
}

pub(crate) fn weekday_name(day: u8) -> &'static str {
    match day % 7 {
        0 => "Monday",
        1 => "Tuesday",
        2 => "Wednesday",
        3 => "Thursday",
        4 => "Friday",
        5 => "Saturday",
        _ => "Sunday",
    }
}

/// Compute the clamped product of smoothed likelihood ratios across context features.
///
/// Each feature `f` is used only when `Some` (current context value is known) and `global >= 3`.
pub(crate) fn context_factor<const N: usize>(
    features: &[Option<FeatureCounts>; N],
    total_w: i64,
    n: i64,
) -> (f64, [Option<f64>; N]) {
    const ALPHA: f64 = 1.0;
    let mut lrs = [None; N];
    let mut product = 1.0;
    let mut any_used = false;
    let total_w_f = total_w.max(0) as f64;
    let n_f = n.max(0) as f64;

    for (idx, feat_opt) in features.iter().enumerate() {
        if let Some(fc) = feat_opt
            && fc.global >= 3
        {
            let p_conn = (fc.hits.max(0) as f64 + ALPHA) / (total_w_f + 2.0 * ALPHA);
            let p_global = (fc.global as f64 + ALPHA) / (n_f.max(fc.global as f64) + 2.0 * ALPHA);
            let lr = p_conn / p_global;
            lrs[idx] = Some(lr);
            product *= lr;
            any_used = true;
        }
    }

    let factor = if any_used {
        product.clamp(0.25, 8.0)
    } else {
        1.0
    };
    (factor, lrs)
}

fn neighbour_hours(hour: Option<u8>) -> [i64; 3] {
    match hour {
        Some(h) => {
            let h = (h % 24) as i64;
            [(h + 23) % 24, h, (h + 1) % 24]
        }
        None => [-1, -1, -1],
    }
}
