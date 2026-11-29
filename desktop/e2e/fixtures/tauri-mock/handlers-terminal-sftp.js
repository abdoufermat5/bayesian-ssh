Object.assign(handlers, {
  count_active_sessions: () => 0,
  close_all_ptys: () => 1,
  // Fake PTY lifecycle; set window.__MOCK_DETACHED / __MOCK_POPOUTS.
  spawn_pty: () => null,
  write_pty: () => null,
  resize_pty: () => null,
  seal_session_ui: () => null,
  close_pty: () => null,
  detach_pty: () => null,
  reattach_pty: (a) => ({
    session_id: a && a.sessionId,
    connection_name: "gpu-trainer",
    buffered_output: "researcher@gpu-a100:~$ nvidia-smi\r\n",
  }),
  open_terminal_window: () => null,
  focus_terminal_window: () => null,
  dock_popout_session: () => null,
  list_detached_sessions: () => window.__MOCK_DETACHED || [],
  list_popout_sessions: () => window.__MOCK_POPOUTS || [],
  claim_popout_session: (a) => ({
    session_id: a && a.sessionId,
    connection_name: "gpu-trainer",
    buffered_output: "researcher@gpu-a100:~$ nvidia-smi\r\n",
  }),
  ack_pty: () => null,
  redraw_pty: () => null,
  attach_pty_output: (a) => ({
    session_id: a && a.sessionId,
    connection_name: "gpu-trainer",
    buffered_output: "",
  }),
  read_primary_selection: () => null,
  read_clipboard_text: () => null,
  write_clipboard_text: () => {
    throw new Error("no native clipboard in the browser");
  },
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
        stdout: dryRun
          ? `[dry-run] would run on ${c.user}@${c.host}: ${a && a.command}`
          : fail
            ? ""
            : ` 10:${12 + i}:04 up ${3 + i} days,  2:11,  1 user,  load average: 0.${i}2, 0.31, 0.28`,
        stderr: fail ? "ssh: connect to host ci-runner-3.lan port 22: Connection timed out" : "",
        exit_code: fail ? 255 : 0,
        success: !fail,
        duration_ms: dryRun ? 1 : 140 + i * 37,
      };
    });
  },
  list_remote_directory: async (a) => {
    const path = (a && a.remotePath) || "/";
    if (window.__SFTP_DELAY) await new Promise((r) => setTimeout(r, window.__SFTP_DELAY));
    if (a && a.connectionName === "edge-proxy-eu") {
      throw "ssh: connect to host eu1.edge.example.net port 22: Connection timed out";
    }
    if (path === "/root") throw "ls: cannot open directory '/root': Permission denied";
    if (path === "/srv") return [];
    const join = (n) => (path.endsWith("/") ? path + n : path + "/" + n);
    const e = (name, is_dir, size, permissions, modified) => ({
      name,
      path: join(name),
      is_dir,
      size,
      permissions,
      modified,
    });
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
      remote_host: p.kind === "dynamic" ? null : (p.remote_host ?? null),
      remote_port:
        p.kind === "dynamic" ? null : p.remote_port != null ? Number(p.remote_port) : null,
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
});
