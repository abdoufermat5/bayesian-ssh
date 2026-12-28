use super::*;

impl AiStore {
    /// Persist a request as `pending`.
    pub fn insert_request(&self, req: &ApprovalRequest) -> Result<()> {
        self.db()?.execute(
            "INSERT OR REPLACE INTO approvals
             (request_id, run_id, client, tier, subject, created_at, expires_at, status)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'pending')",
            params![
                req.request_id,
                req.run_id,
                req.client,
                serde_json::to_string(&req.tier)?,
                serde_json::to_string(&req.subject)?,
                req.created_at,
                req.expires_at
            ],
        )?;
        Ok(())
    }

    /// Store the final outcome of a request (`approved`, `denied` or `expired`).
    pub fn record_outcome(&self, request_id: &str, outcome: &ApprovalOutcome) -> Result<()> {
        let (status, by) = match outcome {
            ApprovalOutcome::Approved { by, .. } => ("approved", Some(by.as_str())),
            ApprovalOutcome::Denied { by, .. } => ("denied", Some(by.as_str())),
            ApprovalOutcome::Expired => ("expired", None),
        };
        self.db()?.execute(
            "UPDATE approvals SET status = ?2, outcome = ?3, decided_at = ?4, decided_by = ?5
             WHERE request_id = ?1",
            params![
                request_id,
                status,
                serde_json::to_string(outcome)?,
                Utc::now().to_rfc3339(),
                by
            ],
        )?;
        Ok(())
    }

    /// `pending`, `approved`, `denied` or `expired`; `None` for an unknown id.
    pub fn request_status(&self, request_id: &str) -> Result<Option<String>> {
        let db = self.db()?;
        Ok(db
            .query_row(
                "SELECT status FROM approvals WHERE request_id = ?1",
                params![request_id],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// The recorded outcome of a decided request.
    pub fn outcome(&self, request_id: &str) -> Result<Option<ApprovalOutcome>> {
        let db = self.db()?;
        let raw: Option<Option<String>> = db
            .query_row(
                "SELECT outcome FROM approvals WHERE request_id = ?1",
                params![request_id],
                |r| r.get(0),
            )
            .optional()?;
        match raw.flatten() {
            Some(s) => Ok(Some(serde_json::from_str(&s)?)),
            None => Ok(None),
        }
    }

    /// Requests still waiting for a decision, oldest first. `run_id = None` = all runs.
    pub fn pending_requests(&self, run_id: Option<&str>) -> Result<Vec<ApprovalRequest>> {
        let db = self.db()?;
        let mut stmt = db.prepare(
            "SELECT request_id, run_id, client, tier, subject, created_at, expires_at
             FROM approvals
             WHERE status = 'pending' AND (?1 IS NULL OR run_id = ?1)
             ORDER BY created_at ASC",
        )?;
        let rows = stmt
            .query_map(params![run_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut out = Vec::with_capacity(rows.len());
        for (request_id, run_id, client, tier, subject, created_at, expires_at) in rows {
            out.push(ApprovalRequest {
                request_id,
                run_id,
                client,
                tier: serde_json::from_str(&tier)?,
                subject: serde_json::from_str(&subject)?,
                created_at,
                expires_at,
                reason: String::new(),
            });
        }
        Ok(out)
    }

    /// Mark every request of a run that is still pending as expired (run ended or crashed).
    pub fn expire_pending(&self, run_id: &str) -> Result<usize> {
        let n = self.db()?.execute(
            "UPDATE approvals SET status = 'expired', outcome = ?2, decided_at = ?3
             WHERE run_id = ?1 AND status = 'pending'",
            params![
                run_id,
                serde_json::to_string(&ApprovalOutcome::Expired)?,
                Utc::now().to_rfc3339()
            ],
        )?;
        Ok(n)
    }

    // ------------------------------------------------------------ grants

    /// Store a grant. An empty `grant_id` is not allowed.
    pub fn add_grant(&self, grant: &Grant) -> Result<()> {
        anyhow::ensure!(!grant.grant_id.is_empty(), "grant without id");
        self.db()?.execute(
            "INSERT OR REPLACE INTO grants
             (grant_id, run_id, tool, hosts, target, expires_at, created_at, revoked)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0)",
            params![
                grant.grant_id,
                grant.run_id,
                serde_json::to_string(&grant.tool)?,
                grant.hosts,
                grant.target,
                grant.expires_at,
                Utc::now().to_rfc3339()
            ],
        )?;
        Ok(())
    }

    /// Grants that are not expired or revoked and apply to `run_id`
    /// (run-scoped grants of that run, plus grants with no run).
    /// `run_id = None` lists every active grant.
    pub fn active_grants(&self, run_id: Option<&str>) -> Result<Vec<Grant>> {
        let db = self.db()?;
        let mut stmt = db.prepare(
            "SELECT grant_id, run_id, tool, hosts, target, expires_at FROM grants
             WHERE revoked = 0 AND (?1 IS NULL OR run_id IS NULL OR run_id = ?1)
             ORDER BY created_at ASC",
        )?;
        let rows = stmt
            .query_map(params![run_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, String>(5)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let now = Utc::now();
        let mut out = Vec::new();
        for (grant_id, run_id, tool, hosts, target, expires_at) in rows {
            let alive = DateTime::parse_from_rfc3339(&expires_at)
                .map(|t| t.with_timezone(&Utc) > now)
                .unwrap_or(false);
            if !alive {
                continue;
            }
            let tool: ToolName = serde_json::from_str(&tool)?;
            out.push(Grant {
                grant_id,
                run_id,
                tool,
                hosts,
                target,
                expires_at,
            });
        }
        Ok(out)
    }

    /// Revoke a grant. Returns false when the id is unknown or already revoked.
    pub fn revoke_grant(&self, grant_id: &str) -> Result<bool> {
        let n = self.db()?.execute(
            "UPDATE grants SET revoked = 1 WHERE grant_id = ?1 AND revoked = 0",
            params![grant_id],
        )?;
        Ok(n > 0)
    }

    // ------------------------------------------------------------ counters
}
