use super::super::sink::HubSink;
use super::super::types::{HandoffRequest, RunSummary, StoredEvent};
use bayesian_ssh::services::ai::types::{
    Analysis, ApprovalRequest, ApprovalSubject, RiskTag, ToolCall, ToolName,
};
use std::collections::BTreeSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Default)]
pub(super) struct Recorder {
    pub(super) runs: Mutex<Vec<Vec<RunSummary>>>,
    pub(super) events: Mutex<Vec<(String, u64)>>,
    pub(super) requests: Mutex<Vec<String>>,
    pub(super) handoffs: Mutex<Vec<HandoffRequest>>,
    pub(super) handoff_snapshots: Mutex<Vec<Vec<HandoffRequest>>>,
    pub(super) errors: Mutex<Vec<String>>,
    pub(super) notified: AtomicUsize,
}

impl HubSink for Recorder {
    fn runs_changed(&self, runs: &[RunSummary]) {
        self.runs.lock().unwrap().push(runs.to_vec());
    }
    fn event(&self, run_id: &str, event: &StoredEvent) {
        self.events.lock().unwrap().push((run_id.into(), event.seq));
    }
    fn request(&self, _run_id: &str, _client: &str, request: &ApprovalRequest) {
        self.notified.fetch_add(1, Ordering::SeqCst);
        self.requests
            .lock()
            .unwrap()
            .push(request.request_id.clone());
    }
    fn handoff(&self, handoff: &HandoffRequest) {
        self.handoffs.lock().unwrap().push(handoff.clone());
    }
    fn handoffs_changed(&self, handoffs: &[HandoffRequest]) {
        self.handoff_snapshots
            .lock()
            .unwrap()
            .push(handoffs.to_vec());
    }
    fn error(&self, _run_id: &str, message: &str) {
        self.errors.lock().unwrap().push(message.into());
    }
}

pub(super) fn call(tool: ToolName, host: Option<&str>, command: Option<&str>) -> ToolCall {
    ToolCall {
        run_id: "run-1".into(),
        call_id: "call-1".into(),
        tool,
        host: host.map(Into::into),
        command: command.map(Into::into),
        path: None,
        args: serde_json::Value::Null,
    }
}

pub(super) fn analysis(tags: &[RiskTag], unknown: Option<&str>) -> Analysis {
    Analysis {
        commands: Vec::new(),
        tags: tags.iter().copied().collect::<BTreeSet<_>>(),
        unknown_reason: unknown.map(Into::into),
    }
}

pub(super) fn request(id: &str, subject: ApprovalSubject) -> ApprovalRequest {
    ApprovalRequest {
        request_id: id.into(),
        run_id: "run-1".into(),
        client: "Claude Code 2.0".into(),
        tier: bayesian_ssh::services::ai::types::Tier::OutOfBand,
        subject,
        created_at: "2026-10-24T10:00:00Z".into(),
        expires_at: "2026-10-24T10:05:00Z".into(),
        reason: String::new(),
    }
}

pub(super) fn call_request(
    id: &str,
    tool: ToolName,
    host: &str,
    tags: &[RiskTag],
) -> ApprovalRequest {
    request(
        id,
        ApprovalSubject::Call {
            call: call(tool, Some(host), Some("systemctl reload nginx")),
            analysis: Some(analysis(tags, None)),
        },
    )
}
