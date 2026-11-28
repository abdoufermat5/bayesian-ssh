use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Persistent Console workspace layout preset (split geometry, tab groups, and pinned hosts).
///
/// `layout_json` holds a versioned JSON payload owned by the Desktop Console layout
/// schema (referencing `connection_id`s rather than ephemeral PTY IDs).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    pub id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub layout_json: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Workspace {
    pub fn new(name: String, description: Option<String>, layout_json: String) -> Self {
        let now = Utc::now();
        Self {
            id: Uuid::new_v4(),
            name,
            description,
            layout_json,
            created_at: now,
            updated_at: now,
        }
    }
}
