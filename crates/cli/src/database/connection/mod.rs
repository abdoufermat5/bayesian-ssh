mod crud;
mod queries;

/// Summary returned by [`Database::add_connections_batch`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct BatchInsertResult {
    pub inserted: usize,
    pub skipped: usize,
    pub errors: Vec<(String, String)>,
}

pub(super) const UPSERT_CONNECTION_SQL: &str = "INSERT INTO connections
 (id, name, host, user, port, bastion, bastion_user, use_kerberos, key_path, created_at, last_used, tags,
  source_id, external_id, stale_since, forward_agent, pending_change, console_uri, provider_meta, local_overrides)
 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
 ON CONFLICT(id) DO UPDATE SET
    name = excluded.name,
    host = excluded.host,
    user = excluded.user,
    port = excluded.port,
    bastion = excluded.bastion,
    bastion_user = excluded.bastion_user,
    use_kerberos = excluded.use_kerberos,
    key_path = excluded.key_path,
    last_used = excluded.last_used,
    tags = excluded.tags,
    source_id = excluded.source_id,
    external_id = excluded.external_id,
    stale_since = excluded.stale_since,
    forward_agent = excluded.forward_agent,
    pending_change = excluded.pending_change,
    console_uri = excluded.console_uri,
    provider_meta = excluded.provider_meta,
    local_overrides = excluded.local_overrides";
