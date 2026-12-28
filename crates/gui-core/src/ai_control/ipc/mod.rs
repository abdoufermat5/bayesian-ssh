//! Persistent Unix control-socket supervisor and operator decision commands.

mod client;
mod handler;

pub(super) use self::handler::run_control_supervisor;
use crate::ai_control::LiveAiSnapshot;

fn sync_run_counts(snapshot: &mut LiveAiSnapshot) {
    for run in &mut snapshot.runs {
        run.pending_count = snapshot
            .approvals
            .iter()
            .filter(|a| a.socket_path == run.socket_path)
            .count();
        run.grant_count = snapshot
            .grants
            .iter()
            .filter(|g| g.socket_path == run.socket_path)
            .count();
    }
}
