//! Policy-governed file transfer tools: `fetch_artifact` and `push_file`.

use super::convert::to_value;
use super::inputs::{FetchArtifactArgs, PushFileArgs};
use super::outputs::{FetchArtifactOut, PushFileOut};
use super::read::resolve_path;
use crate::services::ai::ai_dir;
use crate::services::ai::mcp::context::{RunContext, ToolError, ToolResult};
use crate::services::ai::mcp::util::{path_matches, sh_quote, sha256_hex, short_id};
use crate::services::ai::plan::{
    ChangeRecord, EditBackup, PlanEntry, PlanState, REMOTE_BACKUP_ROOT, backups_dir,
    persist_record, write_private,
};
use crate::services::ai::types::{
    AiEvent, ChangePlan, ExecLimits, ExecMode, Profile, Step, StepAction, ToolName,
};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tracing::warn;

/// Hard streaming size cap for `fetch_artifact` (25 MiB).
pub const FETCH_ARTIFACT_MAX_BYTES: u64 = 25 * 1024 * 1024;

/// Maximum local file size accepted by `push_file` (25 MiB).
pub const PUSH_FILE_MAX_BYTES: u64 = 25 * 1024 * 1024;

/// Sanitize a remote file's basename into a safe local filename (no traversal, no dotfiles).
fn safe_artifact_name(remote_path: &str) -> String {
    let base = remote_path.rsplit('/').next().unwrap_or("artifact");
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_start_matches('.');
    let truncated: String = trimmed.chars().take(120).collect();
    if truncated.is_empty() {
        "artifact".to_string()
    } else {
        truncated
    }
}

/// Destination directory `<ai_dir>/runs/<run_id>/artifacts`.
pub fn artifacts_dir(ctx: &RunContext) -> PathBuf {
    ai_dir(&ctx.config)
        .join("runs")
        .join(&ctx.run_id)
        .join("artifacts")
}

fn unique_artifact_path(dir: &Path, safe_name: &str) -> PathBuf {
    let candidate = dir.join(safe_name);
    if !candidate.exists() {
        return candidate;
    }
    dir.join(format!("{}-{safe_name}", short_id()))
}

pub(super) async fn fetch_artifact(ctx: &Arc<RunContext>, a: FetchArtifactArgs) -> ToolResult {
    let requested = ctx.clean_path(&a.remote_path)?;
    let pre_call = ctx.new_call(
        ToolName::FetchArtifact,
        Some(&a.host),
        None,
        Some(requested.clone()),
        json!({ "host": a.host, "remote_path": requested }),
    );
    if let Some(why) = ctx.path_denied(&requested) {
        return Err(ctx.deny_call(&pre_call, &format!("{requested}: {why}")));
    }

    let conn = ctx.resolve_host(&a.host).await?;
    let facts = ctx.facts(&conn).await;

    // Resolve symlinks on the remote host before checking read_paths / deny_paths so a
    // symlink inside read_paths cannot point at a secret in deny_paths.
    let path = match resolve_path(ctx, &conn, &requested).await {
        Ok(p) => p,
        Err(why) => return Err(ctx.deny_call(&pre_call, &format!("{requested}: {why}"))),
    };
    let call = ctx.new_call(
        ToolName::FetchArtifact,
        Some(&conn.name),
        None,
        Some(path.clone()),
        json!({
            "host": conn.name,
            "remote_path": path,
            "requested_path": requested,
        }),
    );
    if let Some(why) = ctx.path_denied(&path) {
        return Err(ctx.deny_call(&call, &format!("{path} (from {requested}): {why}")));
    }
    ctx.authorize(&call, None, &facts).await?;

    let dir = artifacts_dir(ctx);
    let safe_name = safe_artifact_name(&path);
    let dest = unique_artifact_path(&dir, &safe_name);

    let dl = ctx
        .deps
        .files
        .download_capped(&conn, &path, &dest, FETCH_ARTIFACT_MAX_BYTES)
        .await
        .map_err(|e| ToolError::Failed(format!("{}: {e:#}", conn.name)))?;

    ctx.emit_result(&call, None, dl.sha256.clone(), Vec::new(), None);
    to_value(FetchArtifactOut {
        host: conn.name,
        remote_path: path,
        path: dest.display().to_string(),
        bytes: dl.bytes,
        sha256: dl.sha256,
    })
}

pub(super) async fn push_file(ctx: &Arc<RunContext>, a: PushFileArgs) -> ToolResult {
    let local_clean = ctx.clean_path(&a.local_path)?;
    let remote_path = ctx.clean_path(&a.remote_path)?;
    let change_id = format!("push-{}", short_id());

    let pre_call = ctx.new_call(
        ToolName::PushFile,
        Some(&a.host),
        None,
        Some(remote_path.clone()),
        json!({
            "host": a.host,
            "local_path": local_clean,
            "remote_path": remote_path,
            "change_id": change_id,
        }),
    );

    if ctx.policy.profile == Profile::Observe {
        return Err(ctx.deny_call(
            &pre_call,
            "profile.observe: the observe profile cannot change anything",
        ));
    }
    if let Some(why) = ctx.path_denied(&local_clean) {
        return Err(ctx.deny_call(&pre_call, &format!("local_path '{local_clean}': {why}")));
    }
    if let Some(why) = ctx.path_denied(&remote_path) {
        return Err(ctx.deny_call(&pre_call, &format!("{remote_path}: {why}")));
    }

    // Resolve local symlinks before reading so a symlink cannot smuggle a denied secret.
    let canonical_local = std::fs::canonicalize(&local_clean).map_err(|e| {
        ToolError::Invalid(format!("local_path '{local_clean}' is not accessible: {e}"))
    })?;
    let canonical_local_str = canonical_local.to_string_lossy().into_owned();
    if let Some(why) = ctx.path_denied(&canonical_local_str) {
        return Err(ctx.deny_call(
            &pre_call,
            &format!("local_path '{canonical_local_str}' (from '{local_clean}'): {why}"),
        ));
    }
    let meta = std::fs::metadata(&canonical_local).map_err(|e| {
        ToolError::Invalid(format!(
            "cannot stat local_path '{canonical_local_str}': {e}"
        ))
    })?;
    if !meta.is_file() {
        return Err(ToolError::Invalid(format!(
            "local_path '{canonical_local_str}' is not a regular file"
        )));
    }
    if meta.len() > PUSH_FILE_MAX_BYTES {
        return Err(ToolError::Invalid(format!(
            "local_path '{canonical_local_str}' is {} bytes, exceeding the {PUSH_FILE_MAX_BYTES}-byte limit",
            meta.len()
        )));
    }

    // Defense-in-depth write_paths enforcement (also checked by DefaultPolicyEngine).
    if !ctx.policy.write_paths.is_empty()
        && !ctx
            .policy
            .write_paths
            .iter()
            .any(|p| path_matches(p, &remote_path))
    {
        return Err(ctx.deny_call(
            &pre_call,
            &format!("write_paths: '{remote_path}' is outside the writable paths"),
        ));
    }

    let conn = ctx.resolve_host(&a.host).await?;
    let facts = ctx.facts(&conn).await;
    let call = ctx.new_call(
        ToolName::PushFile,
        Some(&conn.name),
        None,
        Some(remote_path.clone()),
        json!({
            "host": conn.name,
            "local_path": canonical_local_str,
            "remote_path": remote_path,
            "bytes": meta.len(),
            "change_id": change_id,
        }),
    );

    // Check change budget before asking a human for approval.
    ctx.consume_change()?;
    ctx.authorize(&call, None, &facts).await?;

    let data = std::fs::read(&canonical_local)
        .map_err(|e| ToolError::Failed(format!("read local_path '{canonical_local_str}': {e}")))?;
    if data.len() as u64 > PUSH_FILE_MAX_BYTES {
        return Err(ToolError::Invalid(format!(
            "local_path '{canonical_local_str}' exceeded the {PUSH_FILE_MAX_BYTES}-byte limit"
        )));
    }
    let new_sha256 = sha256_hex(&data);
    #[cfg(unix)]
    let local_mode = {
        use std::os::unix::fs::PermissionsExt;
        Some(meta.permissions().mode() & 0o7777)
    };
    #[cfg(not(unix))]
    let local_mode = Some(0o644u32);

    // Back up any existing remote file so `undo` restores it cleanly; for brand-new targets,
    // record a rollback step that removes the pushed file.
    let existing = ctx
        .deps
        .files
        .read(&conn, &remote_path, 0, PUSH_FILE_MAX_BYTES as usize)
        .await
        .ok();

    let (backup, target_mode, rollback_step) = if let Some(orig) = existing {
        if orig.size > PUSH_FILE_MAX_BYTES {
            return Err(ToolError::Failed(format!(
                "existing {remote_path} on {} is {} bytes, too large to back up safely; nothing was changed",
                conn.name, orig.size
            )));
        }
        let original_sha = sha256_hex(&orig.data);
        let dir = backups_dir(ctx, &change_id);
        let local_bak = dir.join("step-1.orig");
        write_private(&local_bak, &orig.data)
            .map_err(|e| ToolError::Failed(format!("local backup {}: {e}", local_bak.display())))?;
        let remote_dir = format!("{REMOTE_BACKUP_ROOT}/{}/{change_id}", ctx.run_id);
        let remote_bak = format!("{remote_dir}/step-1-{}", safe_artifact_name(&remote_path));
        let bcmd = format!(
            "mkdir -p -- {} && cp -p -- {} {}",
            sh_quote(&remote_dir),
            sh_quote(&remote_path),
            sh_quote(&remote_bak)
        );
        let bcall = ctx.new_call(
            ToolName::PushFile,
            Some(&conn.name),
            Some(bcmd.clone()),
            Some(remote_path.clone()),
            json!({ "backup_for": "step-1" }),
        );
        let ex = ctx
            .exec(
                &conn,
                &bcall,
                &bcmd,
                ExecMode::Plain,
                ExecLimits {
                    timeout: Duration::from_secs(30),
                    ..ExecLimits::default()
                },
            )
            .await?;
        if ex.result.exit_code != Some(0) || ex.result.timed_out {
            return Err(ToolError::Failed(format!(
                "could not back up {remote_path} on {}; nothing was changed",
                conn.name
            )));
        }
        let edit_bak = EditBackup {
            step_id: "step-1".into(),
            host: conn.name.clone(),
            path: remote_path.clone(),
            local_backup: local_bak.display().to_string(),
            remote_backup: remote_bak,
            original_sha256: original_sha,
            new_sha256: new_sha256.clone(),
            mode: orig.mode,
        };
        let rollback = Step {
            id: "rollback-1".into(),
            host: Some(conn.name.clone()),
            action: StepAction::Undo {
                step: "step-1".into(),
            },
        };
        (Some(edit_bak), orig.mode.or(local_mode), rollback)
    } else {
        let rollback = Step {
            id: "rollback-1".into(),
            host: Some(conn.name.clone()),
            action: StepAction::Run {
                command: format!("rm -f -- {}", sh_quote(&remote_path)),
            },
        };
        (None, local_mode, rollback)
    };

    let plan = ChangePlan {
        change_id: change_id.clone(),
        run_id: ctx.run_id.clone(),
        title: format!(
            "push {} -> {remote_path} on {}",
            canonical_local_str, conn.name
        ),
        reason: String::new(),
        steps: vec![Step {
            id: "step-1".into(),
            host: Some(conn.name.clone()),
            action: StepAction::EditFile {
                path: remote_path.clone(),
                patch: String::new(),
            },
        }],
        verify: vec![],
        rollback: vec![rollback_step],
    };
    let hash = plan.hash();

    if let Err(e) = ctx
        .deps
        .files
        .write(&conn, &remote_path, &data, target_mode)
        .await
    {
        let _ = ctx.emit(&AiEvent::Change {
            run_id: ctx.run_id.clone(),
            change_id: change_id.clone(),
            plan_hash: hash,
            applied: false,
            undo_point: None,
        });
        return Err(ToolError::FailedAfterRun(format!(
            "{}: write {remote_path}: {e:#}",
            conn.name
        )));
    }

    ctx.emit_result(&call, None, new_sha256.clone(), Vec::new(), None);
    let undo_point = backup
        .as_ref()
        .map(|_| backups_dir(ctx, &change_id).display().to_string());
    let (original_sha256, remote_backup) = match &backup {
        Some(b) => (
            Some(b.original_sha256.clone()),
            Some(b.remote_backup.clone()),
        ),
        None => (None, None),
    };
    let edits = backup.into_iter().collect();
    ctx.plans.insert(PlanEntry {
        plan,
        approved_hash: hash.clone(),
        approved_by: "call approval".into(),
        state: PlanState::Applied,
        record: ChangeRecord {
            edits,
            ..Default::default()
        },
    });
    persist_record(ctx, &change_id);

    if let Err(e) = ctx.emit(&AiEvent::Change {
        run_id: ctx.run_id.clone(),
        change_id: change_id.clone(),
        plan_hash: hash,
        applied: true,
        undo_point: undo_point.clone(),
    }) {
        warn!("audit Change: {e:#}");
    }

    to_value(PushFileOut {
        change_id,
        host: conn.name,
        local_path: canonical_local_str,
        remote_path,
        status: "applied".into(),
        bytes: data.len() as u64,
        new_sha256,
        original_sha256,
        remote_backup,
        undo_point,
        next: "call undo with this change_id to roll back the uploaded file".into(),
    })
}
