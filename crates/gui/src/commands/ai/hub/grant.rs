//! Scoped temporary grants created from an approval click.

use bayesian_ssh::services::ai::types::{
    ApprovalRequest, ApprovalSubject, Grant, RiskTag, ToolName,
};
use uuid::Uuid;

use super::MAX_GRANT_MINUTES;
use crate::commands::CommandError;

/// "Approve and allow for N minutes": a grant for this run, this tool and this
/// host only. Refused where a repeat prompt is the point: destructive,
/// privileged, exfiltrating or unanalysed commands, plans and access requests.
pub(crate) fn build_grant(
    run_id: &str,
    request: &ApprovalRequest,
    minutes: u32,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<Grant, CommandError> {
    let ApprovalSubject::Call { call, analysis } = &request.subject else {
        return Err("A grant covers a single call, not a plan or an access request.".into());
    };
    let host = call
        .host
        .as_deref()
        .filter(|h| !h.is_empty() && !h.contains(['*', '?', '[', ']']))
        .ok_or("A grant needs one named host.")?;
    let blocked = |tag: &RiskTag| {
        matches!(
            tag,
            RiskTag::Destructive | RiskTag::Privilege | RiskTag::ExfilRisk | RiskTag::Unknown
        )
    };
    if matches!(call.tool, ToolName::Run | ToolName::RunMany) && analysis.is_none() {
        return Err("This command was not analysed, so it can't be granted.".into());
    }
    if analysis
        .as_ref()
        .is_some_and(|a| a.unknown_reason.is_some() || a.tags.iter().any(blocked))
    {
        return Err("Destructive, privileged or unclear commands can't be granted.".into());
    }
    let minutes = minutes.min(MAX_GRANT_MINUTES);
    let target = if call.tool == ToolName::EditFile {
        call.path.clone()
    } else {
        None
    };
    Ok(Grant {
        grant_id: Uuid::new_v4().to_string(),
        run_id: Some(run_id.to_string()),
        tool: call.tool,
        hosts: host.to_string(),
        target,
        expires_at: (now + chrono::Duration::minutes(i64::from(minutes))).to_rfc3339(),
    })
}
