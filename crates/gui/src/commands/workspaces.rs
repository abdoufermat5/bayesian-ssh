use super::CommandError;
use super::open_db_and_config;
use bayesian_ssh::models::Workspace;

/// Hard upper bound for a serialized Console workspace layout payload (256 KiB).
pub const MAX_WORKSPACE_LAYOUT_BYTES: usize = 256 * 1024;
const MAX_WORKSPACE_NAME_CHARS: usize = 128;
const MAX_WORKSPACE_DESCRIPTION_CHARS: usize = 512;

fn validate_layout_json(layout_json: &str) -> Result<(), CommandError> {
    if layout_json.len() > MAX_WORKSPACE_LAYOUT_BYTES {
        return Err(format!(
            "Workspace layout exceeds the {} KiB limit.",
            MAX_WORKSPACE_LAYOUT_BYTES / 1024
        )
        .into());
    }
    let parsed: serde_json::Value = serde_json::from_str(layout_json)
        .map_err(|e| CommandError::from(format!("Invalid workspace layout JSON: {e}")))?;
    if !parsed.is_object() {
        return Err("Workspace layout must be a JSON object.".into());
    }
    Ok(())
}

#[tauri::command]
pub async fn list_workspaces() -> Result<Vec<Workspace>, CommandError> {
    tokio::task::spawn_blocking(|| {
        let (db, _) = open_db_and_config()?;
        db.list_workspaces().map_err(CommandError::from)
    })
    .await
    .map_err(|e| CommandError::from(format!("Background task failed: {e}")))?
}

#[tauri::command]
pub async fn save_workspace(
    name: String,
    description: Option<String>,
    layout_json: String,
) -> Result<Workspace, CommandError> {
    tokio::task::spawn_blocking(move || {
        let trimmed_name = name.trim();
        if trimmed_name.is_empty() {
            return Err("Workspace name cannot be empty.".into());
        }
        if trimmed_name.chars().count() > MAX_WORKSPACE_NAME_CHARS {
            return Err(format!(
                "Workspace name must be at most {MAX_WORKSPACE_NAME_CHARS} characters."
            )
            .into());
        }

        let trimmed_description = description
            .map(|d| d.trim().to_string())
            .filter(|d| !d.is_empty());
        if let Some(ref desc) = trimmed_description
            && desc.chars().count() > MAX_WORKSPACE_DESCRIPTION_CHARS
        {
            return Err(format!(
                "Workspace description must be at most {MAX_WORKSPACE_DESCRIPTION_CHARS} characters."
            )
            .into());
        }

        validate_layout_json(&layout_json)?;

        let (db, _) = open_db_and_config()?;
        let workspace = Workspace::new(trimmed_name.to_string(), trimmed_description, layout_json);
        db.upsert_workspace(&workspace)?;
        let saved = db.workspace(trimmed_name)?.unwrap_or(workspace);
        Ok(saved)
    })
    .await
    .map_err(|e| CommandError::from(format!("Background task failed: {e}")))?
}

#[tauri::command]
pub async fn delete_workspace(name_or_id: String) -> Result<(), CommandError> {
    tokio::task::spawn_blocking(move || {
        let trimmed = name_or_id.trim();
        if trimmed.is_empty() {
            return Err("Workspace name or ID cannot be empty.".into());
        }
        let (db, _) = open_db_and_config()?;
        if !db.remove_workspace(trimmed)? {
            return Err(format!("Workspace '{trimmed}' not found.").into());
        }
        Ok(())
    })
    .await
    .map_err(|e| CommandError::from(format!("Background task failed: {e}")))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_layout_json_accepts_valid_object() {
        let payload = r#"{"version":1,"tabs":[],"groups":[],"splits":[]}"#;
        assert!(validate_layout_json(payload).is_ok());
    }

    #[test]
    fn validate_layout_json_rejects_non_object_and_invalid_json() {
        assert!(validate_layout_json("[]").is_err());
        assert!(validate_layout_json("\"hello\"").is_err());
        assert!(validate_layout_json("42").is_err());
        assert!(validate_layout_json("{not valid").is_err());
    }

    #[test]
    fn validate_layout_json_rejects_oversized_payload() {
        let oversized = format!(
            "{{\"blob\":\"{}\"}}",
            "x".repeat(MAX_WORKSPACE_LAYOUT_BYTES + 1)
        );
        let err = validate_layout_json(&oversized).unwrap_err();
        assert!(err.to_string().contains("256 KiB"));
    }
}
