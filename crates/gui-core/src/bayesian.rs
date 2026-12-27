use std::collections::HashMap;

use chrono::{Timelike, Utc};
use serde::{Deserialize, Serialize};

const TIME_BUCKETS: usize = 6; // 4-hour blocks across 24h day

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PredictedAction {
    pub host_name: String,
    pub host_uri: String,
    pub confidence: f32,
    pub predicted_tunnel: Option<String>,
    pub predicted_cwd: Option<String>,
    pub predicted_snippet: Option<String>,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct HostPosterior {
    host_uri: String,
    total_count: u32,
    bucket_counts: [u32; TIME_BUCKETS],
    tunnels: HashMap<String, u32>,
    cwds: HashMap<String, u32>,
    snippets: HashMap<String, u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExtendedBayesianEngine {
    hosts: HashMap<String, HostPosterior>,
    total_observations: u32,
}

impl ExtendedBayesianEngine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn seed_defaults(&mut self) {
        for _ in 0..5 {
            self.observe_session(
                "prod-db-01",
                "ssh://pg@prod-db-01.internal:22",
                Some("5432:127.0.0.1:5432"),
                Some("/var/lib/postgresql"),
                Some("pg_stat_activity"),
            );
        }
        for _ in 0..4 {
            self.observe_session(
                "bastion-eu",
                "ssh://ops@bastion-eu.internal:22",
                Some("1080 (SOCKS5)"),
                Some("/etc/ssh"),
                Some("journalctl -u sshd -n 50"),
            );
        }
        for _ in 0..3 {
            self.observe_session(
                "k8s/gateway",
                "k8s://prod/gateway",
                Some("8443:127.0.0.1:443"),
                Some("/app"),
                Some("kubectl rollout status deploy/gateway"),
            );
        }
        for _ in 0..2 {
            self.observe_session(
                "pve-lxc-104",
                "pve://node01/lxc/104",
                None,
                Some("/srv/staging"),
                Some("pct status 104"),
            );
        }
    }

    pub fn observe_session(
        &mut self,
        host_name: &str,
        host_uri: &str,
        tunnel: Option<&str>,
        cwd: Option<&str>,
        snippet: Option<&str>,
    ) {
        let bucket = current_bucket();
        self.total_observations = self.total_observations.saturating_add(1);
        let entry = self.hosts.entry(host_name.to_string()).or_default();
        if !host_uri.is_empty() {
            entry.host_uri = host_uri.to_string();
        }
        entry.total_count = entry.total_count.saturating_add(1);
        entry.bucket_counts[bucket] = entry.bucket_counts[bucket].saturating_add(1);

        if let Some(t) = tunnel.map(str::trim).filter(|s| !s.is_empty()) {
            *entry.tunnels.entry(t.to_string()).or_insert(0) += 1;
        }
        if let Some(c) = cwd.map(str::trim).filter(|s| !s.is_empty()) {
            *entry.cwds.entry(c.to_string()).or_insert(0) += 1;
        }
        if let Some(s) = snippet.map(str::trim).filter(|s| !s.is_empty()) {
            *entry.snippets.entry(s.to_string()).or_insert(0) += 1;
        }
    }

    pub fn top_predictions(&self, limit: usize) -> Vec<PredictedAction> {
        if self.hosts.is_empty() || limit == 0 {
            return Vec::new();
        }
        let bucket = current_bucket();
        let n_hosts = self.hosts.len() as f32;
        let total = self.total_observations.max(1) as f32;
        let bucket_total: f32 = self
            .hosts
            .values()
            .map(|h| h.bucket_counts[bucket] as f32)
            .sum();

        let mut scored: Vec<(f32, PredictedAction)> = self
            .hosts
            .iter()
            .map(|(name, stats)| {
                // Dirichlet-smoothed global prior * time-of-day likelihood ratio.
                let prior = (stats.total_count as f32 + 1.0) / (total + n_hosts);
                let time_likelihood =
                    (stats.bucket_counts[bucket] as f32 + 0.5) / (bucket_total + 0.5 * n_hosts);
                let raw_score = 0.55 * prior + 0.45 * time_likelihood;

                let tunnel = map_mode(&stats.tunnels);
                let cwd = map_mode(&stats.cwds);
                let snippet = map_mode(&stats.snippets);
                let reason = format!(
                    "{} visits ({} in current 4h window)",
                    stats.total_count, stats.bucket_counts[bucket]
                );

                (
                    raw_score,
                    PredictedAction {
                        host_name: name.clone(),
                        host_uri: stats.host_uri.clone(),
                        confidence: raw_score.clamp(0.0, 0.99),
                        predicted_tunnel: tunnel,
                        predicted_cwd: cwd,
                        predicted_snippet: snippet,
                        reason,
                    },
                )
            })
            .collect();

        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        let max_score = scored.first().map(|s| s.0).unwrap_or(1.0).max(1e-6);

        scored
            .into_iter()
            .take(limit)
            .map(|(raw, mut action)| {
                // Normalize confidence relative to posterior mass with gentle cap.
                action.confidence = (0.35 + 0.60 * (raw / max_score)).clamp(0.0, 0.95);
                action
            })
            .collect()
    }
}

fn current_bucket() -> usize {
    (Utc::now().hour() as usize / 4).min(TIME_BUCKETS - 1)
}

fn map_mode(counts: &HashMap<String, u32>) -> Option<String> {
    counts
        .iter()
        .max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0)))
        .map(|(k, _)| k.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posterior_converges_on_frequent_host_and_context() {
        let mut engine = ExtendedBayesianEngine::new();
        for _ in 0..8 {
            engine.observe_session(
                "db-primary",
                "ssh://db@db-primary:22",
                Some("5432:127.0.0.1:5432"),
                Some("/var/lib/postgresql"),
                Some("psql -U postgres"),
            );
        }
        engine.observe_session(
            "db-primary",
            "ssh://db@db-primary:22",
            Some("6432:127.0.0.1:6432"),
            Some("/etc/pgbouncer"),
            Some("reload"),
        );
        engine.observe_session(
            "scratch-vm",
            "ssh://dev@scratch:22",
            None,
            Some("/tmp"),
            Some("ls"),
        );

        let preds = engine.top_predictions(2);
        assert_eq!(preds.len(), 2);
        assert_eq!(preds[0].host_name, "db-primary");
        assert_eq!(
            preds[0].predicted_tunnel.as_deref(),
            Some("5432:127.0.0.1:5432")
        );
        assert_eq!(
            preds[0].predicted_cwd.as_deref(),
            Some("/var/lib/postgresql")
        );
        assert_eq!(
            preds[0].predicted_snippet.as_deref(),
            Some("psql -U postgres")
        );
        assert!(preds[0].confidence > preds[1].confidence);
    }
}
