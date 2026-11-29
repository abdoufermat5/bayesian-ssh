function mockPrunePlan(req) {
  const base = window.__MOCK_AI_PRUNE_PLAN || {};
  const all = (window.__MOCK_AI_REPORTS || []).filter((r) => r.ended);
  let picked = all;
  if (req.selection.kind === "runs") {
    picked = all.filter((r) => req.selection.ids.includes(r.run_id));
  }
  const runs = picked.map((r) => ({
    run_id: r.run_id,
    client: r.client,
    started: r.started,
    ended: r.ended,
    entries: 6,
    recordings: 1,
    backup_bytes: 1024,
  }));
  return {
    runs,
    skipped_active: [],
    entries: runs.length * 6,
    recordings: runs.length,
    bytes: runs.length * 4096,
    log_bytes_before: 48200,
    mode: req.mode,
    archive_dir: req.mode === "archive" ? req.archive_dir : null,
    ...base,
  };
}

Object.assign(handlers, {
  // bssh AI. Runs and timelines come from the `__MOCK_AI_*` knobs; tests push
  // live changes with `__MOCK_EMIT("ai://runs" | "ai://event" | "ai://request" | "ai-handoff", ...)`.
  ai_list_runs: () => window.__MOCK_AI_RUNS || [],
  ai_run_events: (a) => (window.__MOCK_AI_EVENTS || {})[a && a.runId] || [],
  ai_list_handoffs: () => window.__MOCK_AI_HANDOFFS || [],
  ai_dismiss_handoff: (a) => {
    if (Array.isArray(window.__MOCK_AI_HANDOFFS)) {
      const before = window.__MOCK_AI_HANDOFFS.length;
      window.__MOCK_AI_HANDOFFS = window.__MOCK_AI_HANDOFFS.filter((h) => h.id !== (a && a.id));
      return window.__MOCK_AI_HANDOFFS.length !== before;
    }
    return true;
  },
  ai_decide: () => null,
  ai_stop: () => null,
  ai_revoke_grant: () => null,
  ai_settings: () => {
    if (!window.__MOCK_AI_STATE) {
      const seed = window.__MOCK_AI_SETTINGS || {};
      window.__MOCK_AI_STATE = {
        policies: JSON.parse(JSON.stringify(seed.policies || {})),
        record_output: seed.record_output !== undefined ? seed.record_output : true,
        approval_timeout_secs:
          seed.approval_timeout_secs !== undefined ? seed.approval_timeout_secs : 300,
        trusted_tag_sources: [...(seed.trusted_tag_sources || [])],
        config_path: seed.config_path || "/home/me/.config/bayesian-ssh/envs/default/config.json",
        warnings: seed.warnings || {},
        available_sources: seed.available_sources || ["aws-prod", "ansible"],
        clients: seed.clients || [
          {
            id: "claude-code",
            label: "Claude Code",
            config_path: "/home/me/.claude.json",
            present: true,
            configured: false,
          },
          {
            id: "cursor",
            label: "Cursor",
            config_path: "/home/me/.cursor/mcp.json",
            present: true,
            configured: true,
          },
          {
            id: "codex",
            label: "Codex",
            config_path: "/home/me/.codex/config.toml",
            present: false,
            configured: false,
          },
        ],
        profile_defaults: seed.profile_defaults || {
          observe: {
            profile: "observe",
            scope: { tags: [], hosts: [] },
            approval: {
              default: "out-of-band",
              in_client: [],
              two_person: [],
              two_person_hosts: [],
            },
            read_paths: ["/var/log/**", "/etc/**", "/srv/**"],
            write_paths: [],
            deny_paths: ["/etc/shadow", "**/*.key"],
            deny: ["rm -rf /", "mkfs *"],
            budgets: {
              calls_per_min: 30,
              changes_per_run: 0,
              run_ttl: "2h",
              max_denials_per_min: 5,
            },
            redact: { vault_secrets: true, patterns: "default" },
            allow_tunnels: false,
          },
          operate: {
            profile: "operate",
            scope: { tags: [], hosts: [] },
            approval: {
              default: "out-of-band",
              in_client: [],
              two_person: [],
              two_person_hosts: [],
            },
            read_paths: ["/var/log/**", "/etc/**", "/srv/**"],
            write_paths: [],
            deny_paths: ["/etc/shadow", "**/*.key"],
            deny: ["rm -rf /", "mkfs *"],
            budgets: {
              calls_per_min: 30,
              changes_per_run: 10,
              run_ttl: "2h",
              max_denials_per_min: 5,
            },
            redact: { vault_secrets: true, patterns: "default" },
            allow_tunnels: false,
          },
          oncall: {
            profile: "oncall",
            scope: { tags: [], hosts: [] },
            approval: {
              default: "out-of-band",
              in_client: [],
              two_person: [],
              two_person_hosts: [],
            },
            read_paths: ["/var/log/**", "/etc/**", "/srv/**"],
            write_paths: [],
            deny_paths: ["/etc/shadow", "**/*.key"],
            deny: ["rm -rf /", "mkfs *"],
            budgets: {
              calls_per_min: 60,
              changes_per_run: 20,
              run_ttl: "4h",
              max_denials_per_min: 5,
            },
            redact: { vault_secrets: true, patterns: "default" },
            allow_tunnels: false,
          },
        },
      };
    }
    return JSON.parse(JSON.stringify(window.__MOCK_AI_STATE));
  },
  ai_save_global_settings: (a) => {
    const s = handlers.ai_settings();
    s.approval_timeout_secs = a.approvalTimeoutSecs;
    s.record_output = a.recordOutput;
    s.trusted_tag_sources = [...(a.trustedTagSources || [])];
    window.__MOCK_AI_STATE = s;
    return JSON.parse(JSON.stringify(s));
  },
  ai_save_policy: (a) => {
    const s = handlers.ai_settings();
    if (a.originalName && a.originalName !== a.name) {
      delete s.policies[a.originalName];
    }
    s.policies[a.name] = JSON.parse(JSON.stringify(a.policy));
    window.__MOCK_AI_STATE = s;
    return JSON.parse(JSON.stringify(s));
  },
  ai_delete_policy: (a) => {
    const s = handlers.ai_settings();
    delete s.policies[a.name];
    window.__MOCK_AI_STATE = s;
    return JSON.parse(JSON.stringify(s));
  },
  ai_install_client: (a) => {
    const s = handlers.ai_settings();
    for (const c of s.clients) {
      if (c.id === a.client) c.configured = !a.uninstall;
    }
    window.__MOCK_AI_STATE = s;
    return {
      report: `${a.client}: ${a.uninstall ? "removed bssh" : `installed policy '${a.policyName}'`}`,
      settings: JSON.parse(JSON.stringify(s)),
    };
  },
  ai_reports: () => window.__MOCK_AI_REPORTS || [],
  ai_report: (a) => {
    const r = (window.__MOCK_AI_REPORT || {})[a && a.runId];
    if (!r) throw `no run '${a && a.runId}' in the audit log`;
    return r;
  },
  ai_report_export: (a) => {
    const dir =
      window.__MOCK_AI_SAVE_DIR === undefined ? "/home/user/Downloads" : window.__MOCK_AI_SAVE_DIR;
    if (dir === null) return null;
    const path = `${dir}/bssh-run-${String(a.runId).slice(0, 8)}.${a.format}`;
    (window.__MOCK_AI_SAVED = window.__MOCK_AI_SAVED || []).push(path);
    return path;
  },
  ai_report_view_html: (a) => {
    if (window.__MOCK_AI_VIEW_FAIL) throw "could not open the report: no browser";
    const path = `/home/user/.cache/bssh/ai-reports/${String(a.runId).slice(0, 8)}.html`;
    (window.__MOCK_AI_SAVED = window.__MOCK_AI_SAVED || []).push(path);
    return path;
  },
  // Like the backend: only files the app wrote in this session.
  ai_open_path: (a) => {
    if (!(window.__MOCK_AI_SAVED || []).includes(a.path)) {
      throw "Only report files saved by this app can be opened";
    }
    return null;
  },
  ai_reveal_path: (a) => {
    if (!(window.__MOCK_AI_SAVED || []).includes(a.path)) {
      throw "Only report files saved by this app can be opened";
    }
    return null;
  },
  ai_storage: () =>
    window.__MOCK_AI_STORAGE || {
      log_bytes: 48200,
      recordings_bytes: 1500000,
      backups_bytes: 250000,
      runs_db_bytes: 20480,
      archives_bytes: 0,
      runs: 2,
      oldest: iso(60 * 24 * 40),
    },
  ai_prune_plan: (a) => mockPrunePlan(a.req),
  ai_prune: (a) => {
    const archive_dir =
      a.req.mode === "archive"
        ? a.req.archive_dir || "/home/user/.bssh/ai/archive/20261101-120000"
        : null;
    // Like the backend: the archive's manifest may be revealed.
    if (archive_dir) {
      (window.__MOCK_AI_SAVED = window.__MOCK_AI_SAVED || []).push(`${archive_dir}/manifest.json`);
    }
    return {
      plan: mockPrunePlan(a.req),
      log_bytes_after: 1200,
      archive_dir,
      verify_ok: window.__MOCK_AI_VERIFY_OK !== false,
    };
  },
  ai_pick_archive_dir: () =>
    window.__MOCK_AI_ARCHIVE_DIR === undefined
      ? "/home/user/archives"
      : window.__MOCK_AI_ARCHIVE_DIR,
  list_workspaces: () => getMockWorkspaces(),
  save_workspace: (a) => {
    const name = String((a && a.name) || "").trim();
    if (!name) throw "Workspace name cannot be empty.";
    const layoutJson = String((a && (a.layoutJson ?? a.layout_json)) || "");
    if (layoutJson.length > 256 * 1024) throw "Workspace layout exceeds the 256 KiB limit.";
    let parsed;
    try {
      parsed = JSON.parse(layoutJson);
    } catch (e) {
      throw `Invalid workspace layout JSON: ${e}`;
    }
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
      throw "Workspace layout must be a JSON object.";
    }
    const description =
      a && typeof a.description === "string" && a.description.trim() ? a.description.trim() : null;
    const nowIso = new Date().toISOString();
    const current = getMockWorkspaces();
    const existing = current.find((w) => w.name === name);
    const saved = existing
      ? { ...existing, description, layout_json: layoutJson, updated_at: nowIso }
      : {
          id: "ws-" + newId++,
          name,
          description,
          layout_json: layoutJson,
          created_at: nowIso,
          updated_at: nowIso,
        };
    workspaces = [saved, ...current.filter((w) => w.name !== name)];
    saveMockWorkspaces(workspaces);
    return saved;
  },
  delete_workspace: (a) => {
    const target = String((a && (a.nameOrId ?? a.name_or_id)) || "").trim();
    const current = getMockWorkspaces();
    const before = current.length;
    workspaces = current.filter((w) => w.id !== target && w.name !== target);
    if (workspaces.length === before) throw `Workspace '${target}' not found.`;
    saveMockWorkspaces(workspaces);
    return null;
  },
});
