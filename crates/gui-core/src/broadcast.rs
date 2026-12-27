use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use similar::TextDiff;
use uuid::Uuid;

const UNLOCK_PHRASE: &str = "UNLOCK PROD";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BroadcastTarget {
    pub session_id: Uuid,
    pub label: String,
    pub is_prod: bool,
    pub locked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BroadcastDiffEntry {
    pub session_id: Uuid,
    pub label: String,
    pub matches_baseline: bool,
    pub unified_diff: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BroadcastDiffSummary {
    pub baseline_label: String,
    pub divergent_count: usize,
    pub entries: Vec<BroadcastDiffEntry>,
}

#[derive(Debug, Clone, Default)]
pub struct BroadcastController {
    targets: Vec<BroadcastTarget>,
    buffers: HashMap<Uuid, String>,
    prod_unlocked: bool,
}

impl BroadcastController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn targets(&self) -> &[BroadcastTarget] {
        &self.targets
    }

    pub fn is_prod_unlocked(&self) -> bool {
        self.prod_unlocked
    }

    /// Adds a target. Production targets start locked by default unless
    /// production broadcast has been explicitly unlocked.
    pub fn add_target(&mut self, session_id: Uuid, label: impl Into<String>, is_prod: bool) {
        if let Some(existing) = self.targets.iter_mut().find(|t| t.session_id == session_id) {
            existing.label = label.into();
            existing.is_prod = is_prod;
            existing.locked = is_prod && !self.prod_unlocked;
            return;
        }
        self.targets.push(BroadcastTarget {
            session_id,
            label: label.into(),
            is_prod,
            locked: is_prod && !self.prod_unlocked,
        });
    }

    pub fn remove_target(&mut self, session_id: Uuid) {
        self.targets.retain(|t| t.session_id != session_id);
        self.buffers.remove(&session_id);
    }

    /// Unlocks production broadcast only on exact `"UNLOCK PROD"`
    /// (case-insensitive, trimmed).
    pub fn unlock_prod(&mut self, confirmation_phrase: &str) -> bool {
        if confirmation_phrase
            .trim()
            .eq_ignore_ascii_case(UNLOCK_PHRASE)
        {
            self.prod_unlocked = true;
            for target in &mut self.targets {
                if target.is_prod {
                    target.locked = false;
                }
            }
            true
        } else {
            false
        }
    }

    pub fn lock_prod(&mut self) {
        self.prod_unlocked = false;
        for target in &mut self.targets {
            if target.is_prod {
                target.locked = true;
            }
        }
    }

    /// Returns session IDs eligible to receive broadcast keystrokes.
    pub fn dispatchable_targets(&self) -> Vec<Uuid> {
        self.targets
            .iter()
            .filter(|t| !t.locked)
            .map(|t| t.session_id)
            .collect()
    }

    pub fn record_output(&mut self, session_id: Uuid, chunk: &str) {
        let buf = self.buffers.entry(session_id).or_default();
        buf.push_str(chunk);
        const MAX_BUFFER: usize = 32 * 1024;
        if buf.len() > MAX_BUFFER {
            let mut drop_idx = buf.len() - MAX_BUFFER;
            while !buf.is_char_boundary(drop_idx) {
                drop_idx += 1;
            }
            buf.drain(..drop_idx);
        }
    }

    pub fn clear_buffers(&mut self) {
        self.buffers.clear();
    }

    /// Computes line-level unified diffs against the first active (dispatchable)
    /// target as baseline.
    pub fn compute_diff(&self) -> Option<BroadcastDiffSummary> {
        let active: Vec<&BroadcastTarget> = self.targets.iter().filter(|t| !t.locked).collect();
        let baseline = active.first()?;
        let baseline_text = self
            .buffers
            .get(&baseline.session_id)
            .map(String::as_str)
            .unwrap_or_default();

        let mut entries = Vec::with_capacity(active.len());
        let mut divergent_count = 0usize;

        for target in &active {
            let text = self
                .buffers
                .get(&target.session_id)
                .map(String::as_str)
                .unwrap_or_default();
            if text == baseline_text {
                entries.push(BroadcastDiffEntry {
                    session_id: target.session_id,
                    label: target.label.clone(),
                    matches_baseline: true,
                    unified_diff: String::new(),
                });
            } else {
                divergent_count += 1;
                let diff = TextDiff::from_lines(baseline_text, text)
                    .unified_diff()
                    .header(&baseline.label, &target.label)
                    .to_string();
                entries.push(BroadcastDiffEntry {
                    session_id: target.session_id,
                    label: target.label.clone(),
                    matches_baseline: false,
                    unified_diff: diff,
                });
            }
        }

        Some(BroadcastDiffSummary {
            baseline_label: baseline.label.clone(),
            divergent_count,
            entries,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prod_targets_locked_until_exact_phrase() {
        let mut bc = BroadcastController::new();
        let stg = Uuid::new_v4();
        let prod = Uuid::new_v4();
        bc.add_target(stg, "stg-01", false);
        bc.add_target(prod, "prod-01", true);

        assert_eq!(bc.dispatchable_targets(), vec![stg]);
        assert!(!bc.unlock_prod("unlock"));
        assert_eq!(bc.dispatchable_targets(), vec![stg]);

        assert!(bc.unlock_prod("  unlock prod  "));
        assert_eq!(bc.dispatchable_targets(), vec![stg, prod]);

        bc.lock_prod();
        assert_eq!(bc.dispatchable_targets(), vec![stg]);
    }

    #[test]
    fn detects_stdout_divergence_with_similar() {
        let mut bc = BroadcastController::new();
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        let c = Uuid::new_v4();
        bc.add_target(a, "node-a", false);
        bc.add_target(b, "node-b", false);
        bc.add_target(c, "node-c", false);

        bc.record_output(a, "kernel 6.8.1\nstatus ok\n");
        bc.record_output(b, "kernel 6.8.1\nstatus ok\n");
        bc.record_output(c, "kernel 6.6.9\nstatus degraded\n");

        let summary = bc.compute_diff().expect("diff summary");
        assert_eq!(summary.baseline_label, "node-a");
        assert_eq!(summary.divergent_count, 1);
        assert!(summary.entries[1].matches_baseline);
        assert!(!summary.entries[2].matches_baseline);
        assert!(summary.entries[2].unified_diff.contains("-kernel 6.8.1"));
        assert!(summary.entries[2].unified_diff.contains("+kernel 6.6.9"));
    }
}
