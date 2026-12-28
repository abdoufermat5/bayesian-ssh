use super::*;
use crate::services::ai::audit::{self, LocalAudit};
use crate::services::ai::report;
use crate::services::ai::store::RunRecord;
use crate::services::ai::types::{Decision, ToolCall, ToolName};
use std::sync::Arc;

fn cfg(dir: &Path) -> AppConfig {
    AppConfig {
        database_path: dir.join("env").join("bssh.db"),
        ..Default::default()
    }
}

fn started(id: &str) -> AiEvent {
    AiEvent::RunStarted {
        run_id: id.into(),
        client: "test-agent".into(),
        on_behalf_of: "alice".into(),
        policy: "default".into(),
        policy_hash: "h".into(),
    }
}

fn call(id: &str, n: usize) -> AiEvent {
    AiEvent::Call {
        call: ToolCall {
            run_id: id.into(),
            call_id: format!("c{n}"),
            tool: ToolName::RunReadonly,
            host: Some("web-1".into()),
            command: Some(format!("echo {n}")),
            path: None,
            args: serde_json::json!({}),
        },
        decision: Decision::Allow {
            reason: "read-only".into(),
        },
    }
}

fn ended(id: &str) -> AiEvent {
    AiEvent::RunEnded {
        run_id: id.into(),
        reason: "done".into(),
    }
}

/// A run in the log: start, two calls and (when `finish`) an end, with a recording.
fn add_run(c: &AppConfig, a: &LocalAudit, id: &str, finish: bool) {
    a.append(&started(id)).unwrap();
    for n in 0..2 {
        a.append(&call(id, n)).unwrap();
        let cast = report::cast_path(c, id, &format!("c{n}"));
        std::fs::create_dir_all(cast.parent().unwrap()).unwrap();
        std::fs::write(cast, format!("cast of {id} {n}")).unwrap();
    }
    if finish {
        a.append(&ended(id)).unwrap();
    }
}

fn add_backup(c: &AppConfig, id: &str) -> PathBuf {
    let dir = ai_dir(c).join("backups").join(id).join("change-1");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("s1.orig"), "original").unwrap();
    ai_dir(c).join("backups").join(id)
}

fn req(selection: PruneSelection, mode: PruneMode) -> PruneRequest {
    PruneRequest {
        selection,
        mode,
        what: PruneWhat::default(),
        archive_dir: None,
    }
}

fn runs_req(ids: &[&str]) -> PruneRequest {
    req(
        PruneSelection::Runs {
            ids: ids.iter().map(|s| s.to_string()).collect(),
        },
        PruneMode::Delete,
    )
}

fn seqs(c: &AppConfig) -> Vec<u64> {
    audit::read_entries(c)
        .unwrap()
        .iter()
        .map(|e| e.seq)
        .collect()
}

fn raw_lines(c: &AppConfig) -> Vec<audit::RawEntry> {
    std::fs::read_to_string(audit::events_path(c))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn three_runs() -> (tempfile::TempDir, AppConfig, LocalAudit) {
    let d = tempfile::tempdir().unwrap();
    let c = cfg(d.path());
    let a = LocalAudit::open(&c).unwrap();
    for id in ["run-a", "run-b", "run-c"] {
        add_run(&c, &a, id, true);
    }
    (d, c, a)
}

fn mid_stub_fixture() -> (tempfile::TempDir, AppConfig, LocalAudit) {
    let (d, c, a) = three_runs();
    let out = execute(&c, &runs_req(&["run-b"])).unwrap();
    assert!(out.verify_ok);
    (d, c, a)
}

mod edge;
mod retention;
