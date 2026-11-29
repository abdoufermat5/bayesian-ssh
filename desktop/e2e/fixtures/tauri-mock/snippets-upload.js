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
          {
            name: "service",
            description: "Systemd unit name",
            default: null,
            required: true,
            choices: [],
            raw: false,
          },
          {
            name: "lines",
            description: "Number of lines",
            default: "100",
            required: true,
            choices: ["50", "100", "500"],
            raw: false,
          },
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
          {
            name: "action",
            description: "Action",
            default: "reload",
            required: true,
            choices: ["status", "reload", "restart"],
            raw: false,
          },
          {
            name: "service",
            description: "Service name",
            default: null,
            required: true,
            choices: [],
            raw: false,
          },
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
          {
            name: "subdir",
            description: "Subdirectory to purge",
            default: null,
            required: true,
            choices: [],
            raw: false,
          },
          {
            name: "extra_flags",
            description: "Extra raw flags",
            default: null,
            required: false,
            choices: [],
            raw: true,
          },
        ],
        tags: ["cleanup", "danger"],
        risk: "destructive",
        usage_count: 1,
        last_used: iso(60 * 24),
        created_at: iso(60 * 24 * 5),
        updated_at: iso(60 * 24 * 1),
      },
    ];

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

Object.assign(handlers, {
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
      {
        id: "check",
        name,
        body,
        params: (input.params || []).map((p) => ({ ...p, required: false })),
        risk: input.risk || "readonly",
      },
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
      s.id === key || s.name === key
        ? { ...s, usage_count: (s.usage_count || 0) + 1, last_used: nowIso }
        : s,
    );
    return null;
  },
});
