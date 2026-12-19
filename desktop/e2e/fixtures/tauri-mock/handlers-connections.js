Object.assign(handlers, {
  needs_onboarding: () => !!window.__ONBOARD && !onboardingComplete,
  complete_onboarding: (a) => {
    onboardingComplete = true;
    const p = (a && a.payload) || {};
    if (p.profile_name) {
      envs = envs.map((e) => ({ ...e, is_active: e.name === p.profile_name }));
      if (!envs.some((e) => e.name === p.profile_name)) {
        envs.unshift({ name: p.profile_name, is_active: true });
      }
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
        ? {
            ...c,
            name: (a && a.name) || c.name,
            host: (a && a.host) || c.host,
            user: (a && a.user) || c.user,
            port: (a && a.port) || c.port,
            tags: (a && a.tags) || c.tags,
            use_kerberos: !!(a && a.kerberos),
            bastion: (a && a.bastion) || undefined,
            bastion_user: (a && a.bastionUser) || undefined,
          }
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
  get_agent_status: () => ({
    active: true,
    socket_path: "/run/user/1000/ssh-agent.sock",
    keys: ["ED25519 SHA256:abc me@laptop"],
  }),
  start_agent: () => ({
    active: true,
    socket_path: "/run/user/1000/ssh-agent.sock",
    keys: ["ED25519 SHA256:abc me@laptop"],
  }),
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
    warnings: window.__BATCH_ENV_WARN
      ? ["SSH_AUTH_SOCK is not set; key-based hosts may prompt for a passphrase."]
      : [],
  }),
  // Teams billing: off unless a spec overrides it (self-hosted server).
  teams_billing: () => ({
    billing_enabled: false,
    plan: "free",
    free_seats: 5,
    paid_seats: 0,
    seat_limit: 5,
    seats_used: 2,
    status: null,
    interval: null,
    current_period_end: null,
    cancel_at_period_end: false,
    read_only: false,
  }),
  // Organizations: a server without them unless a spec overrides it.
  teams_orgs: () => null,
  teams_invites: () => [],
  teams_uninvite: () => null,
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
        {
          severity: "critical",
          title: "Private key world-readable",
          description: "~/.ssh/id_rsa_old has mode 644.",
          remediation: "chmod 600 ~/.ssh/id_rsa_old",
        },
        {
          severity: "warning",
          title: "RSA-2048 key in use",
          description: "Consider migrating to ED25519.",
          remediation: "ssh-keygen -t ed25519",
        },
        {
          severity: "info",
          title: "Agent forwarding disabled",
          description: "Good default.",
          remediation: "",
        },
      ],
      total_critical: 1,
      total_warning: 1,
      total_info: 1,
    };
  },
  fix_security_permissions: () => 1,
  get_kerberos_status: () => kerberosStatus(),
  renew_kerberos_ticket: () => kerberosStatus(),
  acquire_kerberos_ticket: () => kerberosStatus(),
  credentials_vault_status: () => ({
    locked: true,
    unlocked: false,
    hasCredentials: false,
    envPassphrase: false,
  }),
  credentials_unlock: () => ({
    locked: false,
    unlocked: true,
    hasCredentials: false,
    envPassphrase: false,
  }),
  credentials_lock: () => ({
    locked: true,
    unlocked: false,
    hasCredentials: false,
    envPassphrase: false,
  }),
  credentials_list: () => [],
  credentials_set: () => null,
  credentials_forget: () => true,
});
