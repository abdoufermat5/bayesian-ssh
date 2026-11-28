/*
 * Throwaway Tauri 2 IPC mock for Playwright end-to-end tests.
 *
 * There is no Tauri runtime in a browser, so this script defines the minimal
 * globals the frontend touches (`window.__TAURI_INTERNALS__`,
 * `window.__TAURI_EVENT_PLUGIN_INTERNALS__`) plus an in-memory backend for
 * every `invoke(cmd, args)` the app performs. It is injected with
 * `page.addInitScript` before the app module is evaluated (see `app.ts`).
 *
 * ## Recorder
 * Every `invoke` is appended to `window.__IPC_LOG` as `{ cmd, args }`, and
 * `window.__IPC_CALLS(cmd)` returns just the argument objects for one command.
 * Tests assert on IPC payloads through these.
 *
 * ## Knobs (set on `window` before the app boots, or via the fixture options)
 *   window.__ONBOARD        - truthy => `needs_onboarding` returns true.
 *   window.__KRB_MODE       - "none" (tools ok, no ticket) | "notools"
 *                             | default (valid ticket).
 *   window.__MOCK_DETACHED  - array of `{ session_id, connection_name }`.
 *   window.__MOCK_POPOUTS   - array of `{ session_id, connection_name, window_label }`.
 *   window.__BATCH_ENV_WARN - truthy => `get_env_status` reports warnings.
 *   window.__SFTP_DELAY     - ms delay for `list_remote_directory`.
 *   window.__AUDIT_DELAY    - ms delay for `run_security_audit`.
 *   window.__BATCH_DELAY    - ms delay for `run_batch_command` (default 300).
 *   window.__MOCK_AI_RUNS   - runs `ai_list_runs` returns (default none).
 *   window.__MOCK_AI_EVENTS - `{ [runId]: StoredEvent[] }` for `ai_run_events`.
 *   window.__MOCK_AI_SETTINGS - what `ai_settings` returns.
 *   window.__MOCK_AI_REPORTS - past runs `ai_reports` returns (default none).
 *   window.__MOCK_AI_REPORT  - `{ [runId]: RunReport }` for `ai_report`.
 *   window.__MOCK_AI_VIEW_FAIL - truthy: `ai_report_view_html` fails.
 *   window.__MOCK_AI_STORAGE - what `ai_storage` returns.
 *   window.__MOCK_AI_PRUNE_PLAN - what `ai_prune_plan` / `ai_prune` report as the plan.
 *   window.__MOCK_AI_ARCHIVE_DIR - what `ai_pick_archive_dir` returns; null = cancelled.
 *   window.__MOCK_AI_SAVE_DIR - where `ai_report_export` "saves"; null = cancelled.
 *   window.__UPLOAD_DELAY   - ms delay per upload progress step (default 20).
 *   window.__UPLOAD_SCP_HOSTS  - host names that report `viaScp` (default
 *                             ["homelab-nas"]).
 *   window.__UPLOAD_FAIL_HOSTS - host names whose upload fails (default
 *                             ["build-runner"]).
 *
 * ## Simulating backend events
 *   window.__MOCK_EMIT(event, payload) delivers `payload` to every listener
 *   registered for `event` (e.g. `__MOCK_EMIT("tauri://drag-drop", {paths})`).
 *   The upload handlers below use it to stream `upload-event` /
 *   `upload-finished` exactly like the Rust side does.
 *
 * ## Command overrides
 *   window.__MOCK_OVERRIDES = { [cmd]: (args) => value }
 * An override replaces the built-in handler (and is also recorded). It may
 * return a value or throw (a string is preserved so the UI surfaces it).
 */
(() => {
  const now = Date.now();
  const iso = (m) => new Date(now - m * 60000).toISOString();

  const seedConnections = () => [
    ["prod-api-01", "10.0.4.12", "deploy", 22, ["prod", "api"], 12, false, "bastion.corp"],
    ["prod-api-02", "10.0.4.13", "deploy", 22, ["prod", "api"], 300, false, "bastion.corp"],
    ["prod-db-primary", "db1.internal.corp", "postgres", 22, ["prod", "db"], 60 * 26, true, null],
    ["staging-web", "staging.example.com", "ubuntu", 2222, ["staging", "web"], 60 * 72, false, null],
    ["build-runner", "ci-runner-3.lan", "ci", 22, ["ci"], null, false, null],
    ["homelab-nas", "192.168.1.20", "admin", 22, ["home"], 60 * 24 * 9, false, null],
    ["gpu-trainer", "gpu-a100.lab.corp", "researcher", 22, ["lab", "gpu"], 45, true, null],
    ["edge-proxy-eu", "eu1.edge.example.net", "root", 22, ["prod", "edge"], null, false, null],
  ].map(([name, host, user, port, tags, used, krb, bastion], i) => ({
    id: "id-" + i,
    name,
    host,
    user,
    port,
    tags,
    use_kerberos: krb,
    bastion: bastion || undefined,
    bastion_user: bastion ? "jump" : undefined,
    key_path: i % 3 === 0 ? "~/.ssh/id_ed25519" : undefined,
    created_at: iso(60 * 24 * 40),
    last_used: used == null ? undefined : iso(used),
  }));

  // Mutable server state; mutations update it so reloads are observable.
  let conns = seedConnections();
  let tunnels = Array.isArray(window.__MOCK_TUNNELS)
    ? window.__MOCK_TUNNELS.map((t) => ({ ...t }))
    : [
        {
          id: "tun-pg-prod",
          name: "pg-prod",
          connection_id: "id-2",
          kind: "local",
          bind_host: "127.0.0.1",
          bind_port: 15432,
          remote_host: "127.0.0.1",
          remote_port: 5432,
          auto_reconnect: true,
          description: "Primary Postgres",
          created_at: iso(60 * 24 * 5),
          updated_at: iso(60 * 24 * 5),
        },
        {
          id: "tun-corp-socks",
          name: "corp-socks",
          connection_id: "id-0",
          kind: "dynamic",
          bind_host: "127.0.0.1",
          bind_port: 1080,
          remote_host: null,
          remote_port: null,
          auto_reconnect: true,
          description: "SOCKS5 bastion proxy",
          created_at: iso(60 * 24 * 4),
          updated_at: iso(60 * 24 * 4),
        },
        {
          id: "tun-lan-web",
          name: "lan-web",
          connection_id: "id-3",
          kind: "local",
          bind_host: "0.0.0.0",
          bind_port: 8080,
          remote_host: "127.0.0.1",
          remote_port: 80,
          auto_reconnect: false,
          description: "Shared LAN preview",
          created_at: iso(60 * 24 * 3),
          updated_at: iso(60 * 24 * 3),
        },
        {
          id: "tun-webhook-dev",
          name: "webhook-dev",
          connection_id: "id-3",
          kind: "remote",
          bind_host: "127.0.0.1",
          bind_port: 9000,
          remote_host: "127.0.0.1",
          remote_port: 3000,
          auto_reconnect: false,
          description: "Remote webhook callback",
          created_at: iso(60 * 24 * 2),
          updated_at: iso(60 * 24 * 2),
        },
      ];
  const activeTunnels = new Map();
  let tunnelSeq = 1;
  let sources = [];
  let envs = [
    { name: "default", is_active: true },
    { name: "work", is_active: false },
  ];
  let activeEnv = "default";
  let settings = {
    theme: "dark",
    auto_start_agent: false,
    kerberos_warn_minutes: 15,
    monitor_kerberos: true,
    default_user: "root",
    default_port: 22,
    timezone: "system",
    enable_sftp: true,
    onboarding_complete: true,
  };
  let onboardingComplete = false;
  const sshKeys = [
    {
      name: "id_ed25519",
      key_type: "ED25519",
      fingerprint: "SHA256:Qx3n0b8kdl2bG9",
      comment: "me@laptop",
      public_key: "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMockEd25519KeyMaterial0001 me@laptop",
      public_key_path: "/home/me/.ssh/id_ed25519.pub",
      private_key_path: "/home/me/.ssh/id_ed25519",
      private_key_permission: "600",
      is_secure: true,
    },
    {
      name: "id_rsa_old",
      key_type: "RSA-2048",
      fingerprint: "SHA256:Zk1uB2mvLx77qa",
      comment: "legacy",
      public_key: "ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAABAMockRsaKeyMaterial0002 legacy",
      public_key_path: "/home/me/.ssh/id_rsa_old.pub",
      private_key_path: "/home/me/.ssh/id_rsa_old",
      private_key_permission: "644",
      is_secure: false,
    },
  ];

  // ── Snippets mock store ────────────────────────────────────────────────────
  const posixShellQuote = (val) => "'" + String(val).replace(/'/g, "'\\''") + "'";
  const isValidParamName = (n) => /^[A-Za-z_][A-Za-z0-9_-]*$/.test(n);

  function renderMockSnippet(snippet, paramsMap, targetCount) {
    const body = snippet.body || "";
    const paramDefs = new Map((snippet.params || []).map((p) => [p.name, p]));
    const missing = [];
    const rawUsed = [];
    let rendered = "";
    let rest = body;

    while (rest.length > 0) {
      const openIdx = rest.indexOf("{{");
      const closeIdx = rest.indexOf("}}");
      if (openIdx === -1 && closeIdx === -1) {
        rendered += rest;
        break;
      }
      if (openIdx === -1 || (closeIdx !== -1 && closeIdx < openIdx)) {
        throw "Malformed placeholder: stray '}}' without matching '{{'.";
      }
      rendered += rest.slice(0, openIdx);
      const afterOpen = rest.slice(openIdx + 2);
      const endRel = afterOpen.indexOf("}}");
      if (endRel === -1) throw "Malformed placeholder: unclosed '{{'.";
      const inner = afterOpen.slice(0, endRel);
      if (inner.includes("{{")) throw "Malformed placeholder: nested '{{' inside placeholder.";
      const name = inner.trim();
      if (!name || !isValidParamName(name)) {
        throw `Malformed placeholder '{{${name}}}'.`;
      }
      const def = paramDefs.get(name);
      const required = def ? def.required !== false : true;
      const supplied = paramsMap && paramsMap[name] ? String(paramsMap[name]) : "";
      const fallback = def && def.default ? String(def.default) : "";
      const resolved = supplied || fallback;
      if (!resolved && required) {
        if (!missing.includes(name)) missing.push(name);
      } else {
        if (def && Array.isArray(def.choices) && def.choices.length > 0 && (resolved || required)) {
          if (!def.choices.includes(resolved)) {
            throw `Invalid value '${resolved}' for parameter '${name}'. Allowed choices: ${def.choices.join(", ")}.`;
          }
        }
        if (def && def.raw) {
          if (!rawUsed.includes(name)) rawUsed.push(name);
          rendered += resolved;
        } else {
          rendered += posixShellQuote(resolved);
        }
      }
      rest = afterOpen.slice(endRel + 2);
    }

    if (missing.length > 0) {
      throw `Missing required parameter(s): ${missing.join(", ")}.`;
    }

    const requires_confirmation =
      snippet.risk === "destructive" || (snippet.risk === "mutating" && targetCount > 1);

    return {
      snippet_id: snippet.id,
      snippet_name: snippet.name,
      rendered,
      risk: snippet.risk,
      target_count: targetCount,
      requires_confirmation,
      raw_params_used: rawUsed,
    };
  }

  let snippets = window.__MOCK_SNIPPETS
    ? JSON.parse(JSON.stringify(window.__MOCK_SNIPPETS))
    : [
        {
          id: "snip-1",
          name: "tail-service-logs",
          description: "Inspect recent journald logs for a unit",
          body: "journalctl -u {{service}} -n {{lines}} --no-pager",
          params: [
            { name: "service", description: "Systemd unit name", default: null, required: true, choices: [], raw: false },
            { name: "lines", description: "Number of lines", default: "100", required: true, choices: ["50", "100", "500"], raw: false },
          ],
          tags: ["logs", "systemd"],
          risk: "readonly",
          usage_count: 5,
          last_used: iso(15),
          created_at: iso(60 * 24 * 10),
          updated_at: iso(60 * 24 * 2),
        },
        {
          id: "snip-2",
          name: "restart-service",
          description: "Reload or restart a systemd service",
          body: "sudo systemctl {{action}} {{service}}",
          params: [
            { name: "action", description: "Action", default: "reload", required: true, choices: ["status", "reload", "restart"], raw: false },
            { name: "service", description: "Service name", default: null, required: true, choices: [], raw: false },
          ],
          tags: ["systemd", "ops"],
          risk: "mutating",
          usage_count: 2,
          last_used: iso(120),
          created_at: iso(60 * 24 * 8),
          updated_at: iso(60 * 24 * 1),
        },
        {
          id: "snip-3",
          name: "purge-cache-dir",
          description: "Delete cached artifacts under /var/cache",
          body: "sudo rm -rf /var/cache/{{subdir}} {{extra_flags}}",
          params: [
            { name: "subdir", description: "Subdirectory to purge", default: null, required: true, choices: [], raw: false },
            { name: "extra_flags", description: "Extra raw flags", default: null, required: false, choices: [], raw: true },
          ],
          tags: ["cleanup", "danger"],
          risk: "destructive",
          usage_count: 1,
          last_used: iso(60 * 24),
          created_at: iso(60 * 24 * 5),
          updated_at: iso(60 * 24 * 1),
        },
      ];

  const buildHistory = () => {
    const history = conns.slice(0, 6).flatMap((c, i) => [
      {
        connection_name: c.name,
        started_at: iso(i * 90 + 5),
        ended_at: iso(i * 90),
        status: i === 2 ? { Error: "Connection refused" } : "Success",
        exit_code: i === 2 ? 255 : 0,
        duration: 300 + i * 120,
      },
      { connection_name: c.name, started_at: iso(i * 90 + 400), ended_at: iso(i * 90 + 380), status: "Success", exit_code: 0, duration: 1200 },
    ]);
    // Real backend shapes: chrono Duration is [secs, nanos]; statuses are
    // SessionStatus variants. A "Terminated" entry with exit code 0 is a
    // success-like outcome and must render as "Succeeded", not "Failed".
    history.unshift(
      { connection_name: "gpu-trainer", started_at: iso(2), status: "Active" },
      { connection_name: "staging-web", started_at: iso(30), ended_at: iso(12), status: "Terminated", exit_code: 0, duration: [1080, 0] },
      { connection_name: "build-runner", started_at: iso(48), ended_at: iso(47), status: "Terminated", exit_code: 130, duration: [42, 500000000] },
    );
    history.push({ connection_name: "homelab-nas", started_at: iso(60 * 24 * 3), ended_at: iso(60 * 24 * 3 - 95), status: "Disconnected", exit_code: 0, duration: [5700, 0] });
    return history;
  };

  const kerberosStatus = () => {
    const mode = window.__KRB_MODE;
    if (mode === "notools") {
      return { tools_available: false, client_configured: false, has_ticket: false, valid: false, principal: null, suggested_principal: null, default_realm: null, config_path: null, cache_path: null, expires_at: null, renew_until: null, renewable: false, seconds_remaining: null };
    }
    if (mode === "none") {
      return { tools_available: true, client_configured: true, has_ticket: false, valid: false, principal: null, suggested_principal: "me@CORP.EXAMPLE", default_realm: "CORP.EXAMPLE", config_path: "/etc/krb5.conf", cache_path: null, expires_at: null, renew_until: null, renewable: false, seconds_remaining: null };
    }
    return { tools_available: true, client_configured: true, has_ticket: true, valid: true, principal: "me@CORP.EXAMPLE", suggested_principal: "me@CORP.EXAMPLE", default_realm: "CORP.EXAMPLE", config_path: "/etc/krb5.conf", cache_path: "/tmp/krb5cc_1000", expires_at: Math.floor(now / 1000) + 3600 * 5, renew_until: Math.floor(now / 1000) + 3600 * 24 * 6, renewable: true, seconds_remaining: Math.max(0, 3600 * 5 - Math.floor((Date.now() - now) / 1000)) };
  };

  let newId = 100;
  const findConn = (idOrName) => conns.find((c) => c.id === idOrName || c.name === idOrName);

  const WORKSPACES_STORAGE_KEY = "__bssh_mock_workspaces__";
  const loadMockWorkspaces = () => {
    try {
      const stored = sessionStorage.getItem(WORKSPACES_STORAGE_KEY);
      if (stored) {
        const parsed = JSON.parse(stored);
        if (Array.isArray(parsed)) return parsed;
      }
    } catch {}
    if (Array.isArray(window.__MOCK_WORKSPACES)) {
      return window.__MOCK_WORKSPACES.map((w) => ({ ...w }));
    }
    return [];
  };
  const saveMockWorkspaces = (list) => {
    try {
      sessionStorage.setItem(WORKSPACES_STORAGE_KEY, JSON.stringify(list));
    } catch {}
  };
  let workspaces = null;
  const getMockWorkspaces = () => {
    if (workspaces === null) workspaces = loadMockWorkspaces();
    return workspaces;
  };

  // ── Upload simulation ──────────────────────────────────────────────────────
  // Mirrors `start_upload` in `crates/gui/src/commands/upload.rs`: progress and
  // completion arrive as Tauri events, not as the invoke's return value.
  const uploadJobs = new Map();
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

  async function simulateUpload(jobId, state, ids, paths, remoteDir) {
    const delay = window.__UPLOAD_DELAY != null ? window.__UPLOAD_DELAY : 20;
    const scpHosts = window.__UPLOAD_SCP_HOSTS || ["homelab-nas"];
    const failHosts = window.__UPLOAD_FAIL_HOSTS || ["build-runner"];
    const total = 1024 * 1024;
    const results = [];
    const hostOf = (id) => conns.find((x) => x.id === id) || conns[0];

    const cancelIfAsked = () => {
      if (!state.cancelled) return false;
      uploadJobs.delete(jobId);
      window.__MOCK_EMIT("upload-finished", { jobId, cancelled: true, results: [], error: null });
      return true;
    };

    for (const localPath of paths) {
      const base = localPath.split("/").filter(Boolean).pop() || "file";
      const dir = remoteDir.endsWith("/") ? remoteDir : remoteDir + "/";
      const remotePath = dir + base;
      const emitEvent = (event) => window.__MOCK_EMIT("upload-event", { jobId, localPath, event });
      const hosts = [];

      for (const id of ids) {
        const c = hostOf(id);
        emitEvent({ kind: "started", connectionId: c.id, name: c.name, host: c.host });
      }

      const steps = 4;
      for (let s = 1; s <= steps; s++) {
        await sleep(delay);
        if (cancelIfAsked()) return;
        for (const id of ids) {
          const c = hostOf(id);
          if (scpHosts.includes(c.name)) continue;
          emitEvent({
            kind: "progress",
            connectionId: c.id,
            bytesDone: Math.round((total * s) / steps),
            bytesTotal: total,
          });
        }
      }

      await sleep(delay);
      if (cancelIfAsked()) return;

      for (const id of ids) {
        const c = hostOf(id);
        const fail = failHosts.includes(c.name);
        const host = {
          connectionId: c.id,
          name: c.name,
          host: c.host,
          ok: !fail,
          error: fail ? `ssh: connect to host ${c.host} port 22: Connection timed out` : null,
          files: 1,
          bytes: fail ? 0 : total,
          viaScp: scpHosts.includes(c.name),
          remotePath,
          elapsedMs: fail ? 320 : 120 + delay * steps,
        };
        hosts.push(host);
        emitEvent({ kind: "finished", result: host });
      }

      results.push({ localPath, hosts });
    }

    uploadJobs.delete(jobId);
    window.__MOCK_EMIT("upload-finished", { jobId, cancelled: false, results, error: null });
  }

  const handlers = {
    needs_onboarding: () => !!window.__ONBOARD && !onboardingComplete,
    complete_onboarding: (a) => {
      onboardingComplete = true;
      const p = (a && a.payload) || {};
      if (p.profile_name) {
        envs = envs.map((e) => ({ ...e, is_active: e.name === p.profile_name }));
        if (!envs.some((e) => e.name === p.profile_name)) envs.unshift({ name: p.profile_name, is_active: true });
        activeEnv = p.profile_name;
      }
      return p.import_ssh_config ? 8 : 0;
    },
    get_active_env: () => activeEnv,
    list_environments: () => envs.map((e) => ({ ...e, is_active: e.name === activeEnv })),
    set_active_env: (a) => {
      activeEnv = a && a.name;
      envs = envs.map((e) => ({ ...e, is_active: e.name === activeEnv }));
      return null;
    },
    create_environment: (a) => {
      envs = [...envs, { name: a && a.name, is_active: false }];
      return null;
    },
    remove_environment: (a) => {
      envs = envs.filter((e) => e.name !== (a && a.name));
      return null;
    },
    get_workspace_info: () => ({
      active_env: activeEnv,
      config_root: "/home/me/.config/bayesian-ssh",
      env_dir: `/home/me/.config/bayesian-ssh/envs/${activeEnv}`,
      config_path: `/home/me/.config/bayesian-ssh/envs/${activeEnv}/config.json`,
      database_path: `/home/me/.config/bayesian-ssh/envs/${activeEnv}/db.sqlite`,
      ssh_config_path: "/home/me/.ssh/config",
      default_user: "root",
      default_port: 22,
      search_mode: "bayesian",
      log_level: "info",
      auto_save_history: true,
      max_history_size: 1000,
    }),
    get_connections: (a) => {
      let r = conns;
      if (a && a.query) r = r.filter((c) => (c.name + c.host + c.user).includes(a.query));
      if (a && a.tagFilter) r = r.filter((c) => c.tags.includes(a.tagFilter));
      return r;
    },
    add_connection: (a) => {
      const name = (a && a.name) || "untitled";
      const conn = {
        id: "id-new-" + newId++,
        name,
        host: (a && a.host) || "",
        user: (a && a.user) || "",
        port: (a && a.port) || 22,
        tags: (a && a.tags) || [],
        use_kerberos: !!(a && a.kerberos),
        bastion: (a && a.bastion) || undefined,
        bastion_user: (a && a.bastionUser) || undefined,
        key_path: (a && a.keyPath) || undefined,
        created_at: iso(0),
      };
      conns = [...conns, conn];
      return null;
    },
    edit_connection: (a) => {
      conns = conns.map((c) =>
        c.id === (a && a.id)
          ? { ...c, name: (a && a.name) || c.name, host: (a && a.host) || c.host, user: (a && a.user) || c.user, port: (a && a.port) || c.port, tags: (a && a.tags) || c.tags, use_kerberos: !!(a && a.kerberos), bastion: (a && a.bastion) || undefined, bastion_user: (a && a.bastionUser) || undefined }
          : c,
      );
      return null;
    },
    remove_connection: (a) => {
      const target = a && a.idOrName;
      conns = conns.filter((c) => c.id !== target && c.name !== target);
      return null;
    },
    list_sources: () => sources,
    add_source: (a) => {
      const source = {
        id: "src-" + newId++,
        name: (a && a.name) || "source",
        kind: (a && a.kind) || "ssh-config",
        config: (a && a.config) || {},
        created_at: iso(0),
        hosts: 0,
        stale: 0,
      };
      sources = [...sources, source];
      return source;
    },
    remove_source: (a) => {
      const target = a && a.name;
      sources = sources.filter((s) => s.name !== target);
      return null;
    },
    sync_source: (a) => ({
      added: 0,
      updated: 0,
      stale: 0,
      unstaled: 0,
      pruned: 0,
      skipped_invalid: 0,
      renamed: [],
      duplicates: [],
      dry_run: !!(a && (a.dryRun || a.dry_run)),
    }),
    get_stats: () => ({
      total_connections: conns.length,
      most_used: conns[0],
      recently_used: conns.slice(0, 4),
      by_tag: (() => {
        const out = {};
        for (const c of conns) for (const t of c.tags) out[t] = (out[t] || 0) + 1;
        return out;
      })(),
    }),
    get_history: () => buildHistory(),
    load_desktop_settings: () => {
      try {
        const stored = JSON.parse(localStorage.getItem("__mock_settings") || "null");
        if (stored) settings = { ...settings, ...stored };
      } catch {
        /* ignore malformed persistence */
      }
      return settings;
    },
    save_desktop_settings: (a) => {
      if (a && a.settings) {
        settings = { ...settings, ...a.settings };
        try {
          localStorage.setItem("__mock_settings", JSON.stringify(settings));
        } catch {
          /* ignore quota errors */
        }
      }
      return null;
    },
    save_workspace_config: () => null,
    import_ssh_config: () => 2,
    pick_ssh_config_file: () => "/home/me/.ssh/config",
    pick_key_file: () => "/home/me/.ssh/id_ed25519",
    pick_backup_file: () => "/home/me/bssh-backup.enc",
    save_backup_file: () => "/home/me/bssh-backup.enc",
    export_connections_payload: () => "exported",
    import_connections_payload: (a) => {
      if (!a || !a.passphrase) throw "Backup requires passphrase";
      if (a.passphrase !== "pw") throw "Failed to decrypt: wrong Passphrase";
      return 8;
    },
    get_agent_status: () => ({ active: true, socket_path: "/run/user/1000/ssh-agent.sock", keys: ["ED25519 SHA256:abc me@laptop"] }),
    start_agent: () => ({ active: true, socket_path: "/run/user/1000/ssh-agent.sock", keys: ["ED25519 SHA256:abc me@laptop"] }),
    add_key_to_agent: () => null,
    get_app_version: () => "2.4.0",
    update_managed_by: () => null,
    check_update: () => null,
    install_update: () => null,
    // A fresh install: Teams not set up. Tests override this per describe.
    teams_status: () => ({ identity: null, unlocked: false, fingerprint: null, teams: [] }),
    get_env_status: () => ({
      ssh_agent_available: !window.__BATCH_ENV_WARN,
      ssh_auth_sock: window.__BATCH_ENV_WARN ? null : "/run/user/1000/ssh-agent.sock",
      kerberos_available: true,
      warnings: window.__BATCH_ENV_WARN ? ["SSH_AUTH_SOCK is not set; key-based hosts may prompt for a passphrase."] : [],
    }),
    count_active_sessions: () => 0,
    // Teams billing: off unless a spec overrides it (self-hosted server).
    teams_billing: () => ({
      billing_enabled: false, plan: "free", free_seats: 5, paid_seats: 0, seat_limit: 5, seats_used: 2,
      status: null, interval: null, current_period_end: null, cancel_at_period_end: false, read_only: false,
    }),
    // Organizations: a server without them unless a spec overrides it.
    teams_orgs: () => null,
    teams_invites: () => [],
    teams_uninvite: () => null,
    close_all_ptys: () => 1,
    // Fake PTY lifecycle; set window.__MOCK_DETACHED / __MOCK_POPOUTS.
    spawn_pty: () => null,
    write_pty: () => null,
    resize_pty: () => null,
    seal_session_ui: () => null,
    close_pty: () => null,
    detach_pty: () => null,
    reattach_pty: (a) => ({ session_id: a && a.sessionId, connection_name: "gpu-trainer", buffered_output: "researcher@gpu-a100:~$ nvidia-smi\r\n" }),
    open_terminal_window: () => null,
    focus_terminal_window: () => null,
    dock_popout_session: () => null,
    list_detached_sessions: () => window.__MOCK_DETACHED || [],
    list_popout_sessions: () => window.__MOCK_POPOUTS || [],
    claim_popout_session: (a) => ({ session_id: a && a.sessionId, connection_name: "gpu-trainer", buffered_output: "researcher@gpu-a100:~$ nvidia-smi\r\n" }),
    ack_pty: () => null,
    redraw_pty: () => null,
    attach_pty_output: (a) => ({ session_id: a && a.sessionId, connection_name: "gpu-trainer", buffered_output: "" }),
    read_primary_selection: () => null,
    read_clipboard_text: () => null,
    write_clipboard_text: () => { throw new Error("no native clipboard in the browser"); },
    run_batch_command: async (a) => {
      await new Promise((r) => setTimeout(r, window.__BATCH_DELAY || 300));
      const ids = (a && (a.connectionIds || a.connection_ids)) || [];
      return ids.map((id, i) => {
        const c = conns.find((x) => x.id === id) || conns[0];
        const dryRun = !!(a && (a.dryRun || a.dry_run));
        const fail = !dryRun && c.name === "build-runner";
        return {
          connection_id: c.id,
          name: c.name,
          host: c.host,
          user: c.user,
          is_production: c.tags.includes("prod"),
          stdout: dryRun ? `[dry-run] would run on ${c.user}@${c.host}: ${a && a.command}` : fail ? "" : ` 10:${12 + i}:04 up ${3 + i} days,  2:11,  1 user,  load average: 0.${i}2, 0.31, 0.28`,
          stderr: fail ? "ssh: connect to host ci-runner-3.lan port 22: Connection timed out" : "",
          exit_code: fail ? 255 : 0,
          success: !fail,
          duration_ms: dryRun ? 1 : 140 + i * 37,
        };
      });
    },
    list_ssh_keys: () => sshKeys,
    check_env_cert_expiry: () => [],
    explain_connection_rank: (a) => {
      const target = findConn(a && (a.nameOrId || a.name_or_id)) || conns[0];
      const rank = Math.max(1, conns.findIndex((c) => c.id === target.id) + 1);
      const q = a && a.query ? String(a.query).trim() : null;
      return {
        connection_id: target.id,
        connection_name: target.name,
        host: target.host,
        user: target.user,
        last_used: target.last_used || null,
        query: q || null,
        score: 2.15,
        rank,
        total_connections: conns.length,
        prediction_enabled: true,
        capture_cwd: true,
        reason: `4/5 of your sessions from ~/work/api`,
        prev_connection_name: "staging-web",
        breakdown: {
          prior: 0.55,
          likelihood: q ? 0.9 : 1.0,
          recency: 0.92,
          success: 1.0,
          repo: 2.1,
          branch: 1.4,
          hour: 1.35,
          weekday: 1.1,
          after_prev: 1.8,
          network: 1.25,
          context_factor: 4.25,
          repo_hits: 4,
          branch_hits: 3,
          hour_hits: 4,
          weekday_hits: 2,
          after_prev_hits: 3,
          network_hits: 4,
          total_w: 5,
        },
        context: {
          cwd: "/home/me/work/api",
          git_root: "/home/me/work/api",
          git_branch: "main",
          hour: 14,
          weekday: 2,
          prev_connection_id: "id-3",
          network_context: "net:tailscale0",
        },
      };
    },
    generate_ssh_key: (a) => {
      sshKeys.push({
        name: a && a.name,
        key_type: a && a.keyType,
        fingerprint: "SHA256:new" + newId++,
        comment: a && a.name,
        public_key_path: `/home/me/.ssh/${a && a.name}.pub`,
        private_key_path: `/home/me/.ssh/${a && a.name}`,
        private_key_permission: "600",
        is_secure: true,
      });
      return null;
    },
    copy_ssh_key_to_target: (a) => `Public key copied to ${a && a.target}`,
    run_security_audit: async () => {
      if (window.__AUDIT_DELAY) await new Promise((r) => setTimeout(r, window.__AUDIT_DELAY));
      return {
        score: 78,
        grade: "B",
        rating: "Good",
        findings: [
          { severity: "critical", title: "Private key world-readable", description: "~/.ssh/id_rsa_old has mode 644.", remediation: "chmod 600 ~/.ssh/id_rsa_old" },
          { severity: "warning", title: "RSA-2048 key in use", description: "Consider migrating to ED25519.", remediation: "ssh-keygen -t ed25519" },
          { severity: "info", title: "Agent forwarding disabled", description: "Good default.", remediation: "" },
        ],
        total_critical: 1,
        total_warning: 1,
        total_info: 1,
      };
    },
    fix_security_permissions: () => 1,
    pick_upload_files: () => ["/home/me/notes.md"],
    pick_upload_folder: () => "/home/me/project",
    start_upload: async (a) => {
      const jobId = "job-" + newId++;
      const ids = (a && (a.connectionIds || a.connection_ids)) || [];
      const paths = (a && (a.localPaths || a.local_paths)) || [];
      const remoteDir = (a && (a.remoteDir || a.remote_dir)) || "/";
      const state = { cancelled: false };
      uploadJobs.set(jobId, state);
      setTimeout(() => {
        void simulateUpload(jobId, state, ids, paths, remoteDir);
      }, 0);
      return jobId;
    },
    cancel_upload: (a) => {
      const jobId = a && (a.jobId || a.job_id);
      const state = uploadJobs.get(jobId);
      if (state) state.cancelled = true;
      return null;
    },
    get_kerberos_status: () => kerberosStatus(),
    renew_kerberos_ticket: () => kerberosStatus(),
    acquire_kerberos_ticket: () => kerberosStatus(),
    list_remote_directory: async (a) => {
      const path = (a && a.remotePath) || "/";
      if (window.__SFTP_DELAY) await new Promise((r) => setTimeout(r, window.__SFTP_DELAY));
      if (a && a.connectionName === "edge-proxy-eu") throw "ssh: connect to host eu1.edge.example.net port 22: Connection timed out";
      if (path === "/root") throw "ls: cannot open directory '/root': Permission denied";
      if (path === "/srv") return [];
      const join = (n) => (path.endsWith("/") ? path + n : path + "/" + n);
      const e = (name, is_dir, size, permissions, modified) => ({ name, path: join(name), is_dir, size, permissions, modified });
      return [
        e(".cache", true, 4096, "drwx------", "Sep 30 11:02"),
        e(".ssh", true, 4096, "drwx------", "Aug 12 09:14"),
        e("app", true, 4096, "drwxr-xr-x", "Oct  7 18:40"),
        e("backups", true, 4096, "drwxr-x---", "Oct  1 03:00"),
        e("logs", true, 4096, "drwxr-xr-x", "Oct  8 08:12"),
        e(".bashrc", false, 3771, "-rw-r--r--", "Mar 14 2025"),
        e(".env", false, 412, "-rw-------", "Oct  2 16:20"),
        e("current", false, 18, "lrwxrwxrwx", "Oct  7 18:40"),
        e("deploy.sh", false, 2290, "-rwxr-xr-x", "Sep 21 10:05"),
        e("docker-compose.yml", false, 1834, "-rw-r--r--", "Sep 21 10:05"),
        e("dump-2026-10-01.sql.gz", false, 482193408, "-rw-r-----", "Oct  1 03:12"),
        e("logo.png", false, 48211, "-rw-r--r--", "Jun  3 14:22"),
        e("README.md", false, 6120, "-rw-r--r--", "Jul 19 12:00"),
      ];
    },
    save_remote_file: (a) => `/home/me/Downloads/${(a && a.defaultName) || "file"}`,
    download_remote_file: () => 2290,
    create_remote_directory: () => null,
    rename_remote_entry: () => null,
    delete_remote_entry: () => null,
    // Snippets & Runbooks
    list_snippets: () => JSON.parse(JSON.stringify(snippets)),
    save_snippet: (a) => {
      const input = (a && a.snippet) || {};
      const name = String(input.name || "").trim();
      const body = String(input.body || "").replace(/[\r\n]+$/, "");
      if (!name) throw "Snippet name cannot be empty.";
      if (!body.trim()) throw "Snippet command body cannot be empty.";
      // Validate template syntax before saving
      renderMockSnippet(
        { id: "check", name, body, params: (input.params || []).map((p) => ({ ...p, required: false })), risk: input.risk || "readonly" },
        {},
        1,
      );
      const nowIso = iso(0);
      if (input.id) {
        const existing = snippets.find((s) => s.id === input.id);
        if (!existing) throw `Snippet '${input.id}' not found.`;
        const updated = {
          ...existing,
          name,
          description: input.description || null,
          body,
          params: input.params || [],
          tags: input.tags || [],
          risk: input.risk || "readonly",
          updated_at: nowIso,
        };
        snippets = snippets.map((s) => (s.id === input.id ? updated : s));
        return JSON.parse(JSON.stringify(updated));
      }
      if (snippets.some((s) => s.name === name)) {
        throw `A snippet named '${name}' already exists.`;
      }
      const created = {
        id: "snip-new-" + newId++,
        name,
        description: input.description || null,
        body,
        params: input.params || [],
        tags: input.tags || [],
        risk: input.risk || "readonly",
        usage_count: 0,
        last_used: null,
        created_at: nowIso,
        updated_at: nowIso,
      };
      snippets = [created, ...snippets];
      return JSON.parse(JSON.stringify(created));
    },
    delete_snippet: (a) => {
      const key = a && (a.idOrName || a.id_or_name);
      const before = snippets.length;
      snippets = snippets.filter((s) => s.id !== key && s.name !== key);
      return snippets.length < before;
    },
    render_snippet_preview: (a) => {
      const key = a && (a.idOrName || a.id_or_name);
      const paramsMap = (a && (a.paramsMap || a.params_map)) || {};
      const targetCount = Number((a && (a.targetCount ?? a.target_count)) ?? 1);
      const snippet = snippets.find((s) => s.id === key || s.name === key);
      if (!snippet) throw `Snippet '${key}' not found.`;
      return renderMockSnippet(snippet, paramsMap, targetCount);
    },
    record_snippet_use: (a) => {
      const key = a && (a.idOrName || a.id_or_name);
      const nowIso = iso(0);
      snippets = snippets.map((s) =>
        s.id === key || s.name === key ? { ...s, usage_count: (s.usage_count || 0) + 1, last_used: nowIso } : s,
      );
      return null;
    },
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
          approval_timeout_secs: seed.approval_timeout_secs !== undefined ? seed.approval_timeout_secs : 300,
          trusted_tag_sources: [...(seed.trusted_tag_sources || [])],
          config_path: seed.config_path || "/home/me/.config/bayesian-ssh/envs/default/config.json",
          warnings: seed.warnings || {},
          available_sources: seed.available_sources || ["aws-prod", "ansible"],
          clients: seed.clients || [
            { id: "claude-code", label: "Claude Code", config_path: "/home/me/.claude.json", present: true, configured: false },
            { id: "cursor", label: "Cursor", config_path: "/home/me/.cursor/mcp.json", present: true, configured: true },
            { id: "codex", label: "Codex", config_path: "/home/me/.codex/config.toml", present: false, configured: false },
          ],
          profile_defaults: seed.profile_defaults || {
            observe: {
              profile: "observe",
              scope: { tags: [], hosts: [] },
              approval: { default: "out-of-band", in_client: [], two_person: [], two_person_hosts: [] },
              read_paths: ["/var/log/**", "/etc/**", "/srv/**"],
              write_paths: [],
              deny_paths: ["/etc/shadow", "**/*.key"],
              deny: ["rm -rf /", "mkfs *"],
              budgets: { calls_per_min: 30, changes_per_run: 0, run_ttl: "2h", max_denials_per_min: 5 },
              redact: { vault_secrets: true, patterns: "default" },
              allow_tunnels: false,
            },
            operate: {
              profile: "operate",
              scope: { tags: [], hosts: [] },
              approval: { default: "out-of-band", in_client: [], two_person: [], two_person_hosts: [] },
              read_paths: ["/var/log/**", "/etc/**", "/srv/**"],
              write_paths: [],
              deny_paths: ["/etc/shadow", "**/*.key"],
              deny: ["rm -rf /", "mkfs *"],
              budgets: { calls_per_min: 30, changes_per_run: 10, run_ttl: "2h", max_denials_per_min: 5 },
              redact: { vault_secrets: true, patterns: "default" },
              allow_tunnels: false,
            },
            oncall: {
              profile: "oncall",
              scope: { tags: [], hosts: [] },
              approval: { default: "out-of-band", in_client: [], two_person: [], two_person_hosts: [] },
              read_paths: ["/var/log/**", "/etc/**", "/srv/**"],
              write_paths: [],
              deny_paths: ["/etc/shadow", "**/*.key"],
              deny: ["rm -rf /", "mkfs *"],
              budgets: { calls_per_min: 60, changes_per_run: 20, run_ttl: "4h", max_denials_per_min: 5 },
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
      const dir = window.__MOCK_AI_SAVE_DIR === undefined ? "/home/user/Downloads" : window.__MOCK_AI_SAVE_DIR;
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
      if (!(window.__MOCK_AI_SAVED || []).includes(a.path)) throw "Only report files saved by this app can be opened";
      return null;
    },
    ai_reveal_path: (a) => {
      if (!(window.__MOCK_AI_SAVED || []).includes(a.path)) throw "Only report files saved by this app can be opened";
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
        a.req.mode === "archive" ? a.req.archive_dir || "/home/user/.bssh/ai/archive/20261101-120000" : null;
      // Like the backend: the archive's manifest may be revealed.
      if (archive_dir) (window.__MOCK_AI_SAVED = window.__MOCK_AI_SAVED || []).push(`${archive_dir}/manifest.json`);
      return { plan: mockPrunePlan(a.req), log_bytes_after: 1200, archive_dir, verify_ok: window.__MOCK_AI_VERIFY_OK !== false };
    },
    ai_pick_archive_dir: () => (window.__MOCK_AI_ARCHIVE_DIR === undefined ? "/home/user/archives" : window.__MOCK_AI_ARCHIVE_DIR),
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
      const description = a && typeof a.description === "string" && a.description.trim() ? a.description.trim() : null;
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
    list_tunnels: () => [...tunnels].sort((a, b) => a.name.localeCompare(b.name)),
    list_active_tunnels: () =>
      Array.from(activeTunnels.entries()).map(([tunnel_id, state]) => ({ tunnel_id, state })),
    save_tunnel: (a) => {
      const p = (a && a.payload) || {};
      const name = String(p.name || "").trim();
      if (!name) throw "Tunnel name cannot be empty.";
      if (tunnels.some((t) => t.name === name && t.id !== p.id)) {
        throw "A tunnel with this name already exists.";
      }
      const nowIso = new Date().toISOString();
      const normalized = {
        id: p.id || "tun-new-" + tunnelSeq++,
        name,
        connection_id: p.connection_id,
        kind: p.kind || "local",
        bind_host: String(p.bind_host || "127.0.0.1").trim(),
        bind_port: Number(p.bind_port),
        remote_host: p.kind === "dynamic" ? null : p.remote_host ?? null,
        remote_port: p.kind === "dynamic" ? null : p.remote_port != null ? Number(p.remote_port) : null,
        auto_reconnect: !!p.auto_reconnect,
        description: p.description ? String(p.description).trim() : null,
        created_at: nowIso,
        updated_at: nowIso,
      };
      const idx = tunnels.findIndex((t) => t.id === normalized.id);
      if (idx >= 0) {
        normalized.created_at = tunnels[idx].created_at;
        tunnels[idx] = normalized;
      } else {
        tunnels.push(normalized);
      }
      return normalized;
    },
    delete_tunnel: (a) => {
      const id = a && a.id;
      const target = tunnels.find((t) => t.id === id || t.name === id);
      if (!target) throw "Tunnel not found.";
      if (activeTunnels.delete(target.id)) {
        window.__MOCK_EMIT("tunnel-status", {
          tunnel_id: target.id,
          state: { state: "stopped" },
        });
      }
      tunnels = tunnels.filter((t) => t.id !== target.id);
      return null;
    },
    start_tunnel: (a) => {
      const id = a && a.id;
      const target = tunnels.find((t) => t.id === id || t.name === id);
      if (!target) throw "Tunnel not found.";
      if (activeTunnels.size >= 32) {
        throw "Maximum concurrent active tunnels reached (32). Stop an active tunnel first.";
      }
      const state = {
        state: "active",
        since: new Date().toISOString(),
        active_conns: 0,
      };
      activeTunnels.set(target.id, state);
      window.__MOCK_EMIT("tunnel-status", { tunnel_id: target.id, state });
      return { tunnel_id: target.id, state };
    },
    stop_tunnel: (a) => {
      const id = a && a.id;
      const target = tunnels.find((t) => t.id === id || t.name === id);
      const tid = target ? target.id : id;
      activeTunnels.delete(tid);
      const state = { state: "stopped" };
      window.__MOCK_EMIT("tunnel-status", { tunnel_id: tid, state });
      return { tunnel_id: tid, state };
    },
  };

  function mockPrunePlan(req) {
    const base = window.__MOCK_AI_PRUNE_PLAN || {};
    const all = (window.__MOCK_AI_REPORTS || []).filter((r) => r.ended);
    let picked = all;
    if (req.selection.kind === "runs") picked = all.filter((r) => req.selection.ids.includes(r.run_id));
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

  const sessionChannels = new Map();

  function isChannel(v) {
    if (!v) return false;
    if (typeof v === "string" && v.startsWith("__CHANNEL__:")) return true;
    if (typeof v === "object") {
      if (typeof v.toJSON === "function") {
        try {
          const json = v.toJSON();
          if (typeof json === "string" && json.startsWith("__CHANNEL__:")) return true;
        } catch {}
      }
      if (typeof v.__TAURI_TO_IPC_KEY__ === "function") {
        try {
          const res = v.__TAURI_TO_IPC_KEY__();
          if (typeof res === "string" && res.startsWith("__CHANNEL__:")) return true;
        } catch {}
      }
    }
    return false;
  }

  function getChannelId(v) {
    if (!v) return null;
    if (typeof v === "string" && v.startsWith("__CHANNEL__:")) {
      return parseInt(v.slice("__CHANNEL__:".length), 10);
    }
    if (typeof v === "object") {
      if (typeof v.id === "number") return v.id;
      if (typeof v.toJSON === "function") {
        try {
          const json = v.toJSON();
          if (typeof json === "string" && json.startsWith("__CHANNEL__:")) {
            return parseInt(json.slice("__CHANNEL__:".length), 10);
          }
        } catch {}
      }
      if (typeof v.__TAURI_TO_IPC_KEY__ === "function") {
        try {
          const res = v.__TAURI_TO_IPC_KEY__();
          if (typeof res === "string" && res.startsWith("__CHANNEL__:")) {
            return parseInt(res.slice("__CHANNEL__:".length), 10);
          }
        } catch {}
      }
    }
    return null;
  }

  function sanitizeForLog(obj) {
    if (obj === null || obj === undefined) return obj;
    if (isChannel(obj)) return "__CHANNEL__";
    if (Array.isArray(obj)) return obj.map(sanitizeForLog);
    if (typeof obj === "object") {
      const copy = {};
      for (const [k, v] of Object.entries(obj)) {
        copy[k] = sanitizeForLog(v);
      }
      return copy;
    }
    return obj;
  }

  window.__IPC_LOG = [];
  window.__IPC_CALLS = (cmd) =>
    window.__IPC_LOG.filter((entry) => entry.cmd === cmd).map((entry) => entry.args);
  window.__MOCK_RESET = () => {
    window.__IPC_LOG.length = 0;
    sessionChannels.clear();
  };
  window.__MOCK_PTY_OUTPUT = (sessionId, data) => {
    const entry = sessionChannels.get(sessionId);
    if (!entry) {
      console.warn("[mock] no channel for session", sessionId);
      return false;
    }
    const bytes = new TextEncoder().encode(data).length;
    const rawMessage = {
      index: entry.nextIndex++,
      message: { data, bytes },
    };
    window.__TAURI_INTERNALS__.runCallback(entry.channelId, rawMessage);
    return true;
  };
  // Tauri event delivery: `listen()` hands the backend a callback id, and
  // emitting replays the event through `runCallback`. `__MOCK_EMIT` stands in
  // for a Rust `emit` so tests (and the upload simulation) can push events.
  const eventListeners = Object.create(null);
  window.__MOCK_EMIT = (event, payload) => {
    for (const listener of eventListeners[event] || []) {
      window.__TAURI_INTERNALS__.runCallback(listener.handlerId, {
        event,
        id: listener.eventId,
        payload,
      });
    }
  };

  let cbId = 1;
  window.__TAURI_INTERNALS__ = {
    metadata: { currentWindow: { label: "main" }, currentWebview: { label: "main", windowLabel: "main" } },
    transformCallback: (cb) => {
      const id = cbId++;
      window["_" + id] = cb;
      return id;
    },
    unregisterCallback: () => {},
    runCallback: (id, data) => {
      const cb = window["_" + id];
      if (typeof cb === "function") cb(data);
    },
    convertFileSrc: (p) => p,
    invoke: async (cmd, args) => {
      const sid = args && (args.sessionId || args.session_id);
      if (sid && args && args.output) {
        const channelId = getChannelId(args.output);
        if (channelId != null) {
          sessionChannels.set(sid, { channelId, nextIndex: 0 });
        }
      }
      window.__IPC_LOG.push({ cmd, args: args === undefined ? null : sanitizeForLog(args) });
      if (cmd === "plugin:event|listen") {
        const event = args && args.event;
        const handler = args && args.handler;
        const eventId = cbId++;
        if (event != null && handler != null) {
          (eventListeners[event] || (eventListeners[event] = [])).push({
            eventId,
            handlerId: handler,
          });
        }
        return eventId;
      }
      if (cmd === "plugin:event|unlisten") {
        const list = eventListeners[args && args.event];
        if (list) {
          const i = list.findIndex((l) => l.eventId === (args && args.eventId));
          if (i >= 0) list.splice(i, 1);
        }
        return null;
      }
      if (cmd.startsWith("plugin:event|")) return cbId++;
      if (cmd.startsWith("plugin:window|is_")) return false;
      if (cmd.startsWith("plugin:")) return null;
      const overrides = window.__MOCK_OVERRIDES || {};
      const handler = Object.prototype.hasOwnProperty.call(overrides, cmd) ? overrides[cmd] : handlers[cmd];
      if (!handler) {
        console.warn("[mock] unhandled command", cmd, args);
        return null;
      }
      const result = await handler(args);
      if (result === undefined) return null;
      return JSON.parse(JSON.stringify(result));
    },
  };
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
})();
