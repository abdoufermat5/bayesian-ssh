/*
 * Throwaway Tauri 2 IPC mock for Playwright end-to-end tests.
 *
 * There is no Tauri runtime in a browser, so these modules (assembled into a
 * single IIFE by `fixtures/app.ts`) define the minimal globals the frontend
 * touches (`window.__TAURI_INTERNALS__`,
 * `window.__TAURI_EVENT_PLUGIN_INTERNALS__`) plus an in-memory backend for
 * every `invoke(cmd, args)` the app performs.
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
 *
 * ## Command overrides
 *   window.__MOCK_OVERRIDES = { [cmd]: (args) => value }
 * An override replaces the built-in handler (and is also recorded). It may
 * return a value or throw (a string is preserved so the UI surfaces it).
 */
const now = Date.now();
const iso = (m) => new Date(now - m * 60000).toISOString();

const seedConnections = () =>
  [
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
    {
      connection_name: c.name,
      started_at: iso(i * 90 + 400),
      ended_at: iso(i * 90 + 380),
      status: "Success",
      exit_code: 0,
      duration: 1200,
    },
  ]);
  // Real backend shapes: chrono Duration is [secs, nanos]; statuses are
  // SessionStatus variants. A "Terminated" entry with exit code 0 is a
  // success-like outcome and must render as "Succeeded", not "Failed".
  history.unshift(
    { connection_name: "gpu-trainer", started_at: iso(2), status: "Active" },
    {
      connection_name: "staging-web",
      started_at: iso(30),
      ended_at: iso(12),
      status: "Terminated",
      exit_code: 0,
      duration: [1080, 0],
    },
    {
      connection_name: "build-runner",
      started_at: iso(48),
      ended_at: iso(47),
      status: "Terminated",
      exit_code: 130,
      duration: [42, 500000000],
    },
  );
  history.push({
    connection_name: "homelab-nas",
    started_at: iso(60 * 24 * 3),
    ended_at: iso(60 * 24 * 3 - 95),
    status: "Disconnected",
    exit_code: 0,
    duration: [5700, 0],
  });
  return history;
};

const kerberosStatus = () => {
  const mode = window.__KRB_MODE;
  if (mode === "notools") {
    return {
      tools_available: false,
      client_configured: false,
      has_ticket: false,
      valid: false,
      principal: null,
      suggested_principal: null,
      default_realm: null,
      config_path: null,
      cache_path: null,
      expires_at: null,
      renew_until: null,
      renewable: false,
      seconds_remaining: null,
    };
  }
  if (mode === "none") {
    return {
      tools_available: true,
      client_configured: true,
      has_ticket: false,
      valid: false,
      principal: null,
      suggested_principal: "me@CORP.EXAMPLE",
      default_realm: "CORP.EXAMPLE",
      config_path: "/etc/krb5.conf",
      cache_path: null,
      expires_at: null,
      renew_until: null,
      renewable: false,
      seconds_remaining: null,
    };
  }
  return {
    tools_available: true,
    client_configured: true,
    has_ticket: true,
    valid: true,
    principal: "me@CORP.EXAMPLE",
    suggested_principal: "me@CORP.EXAMPLE",
    default_realm: "CORP.EXAMPLE",
    config_path: "/etc/krb5.conf",
    cache_path: "/tmp/krb5cc_1000",
    expires_at: Math.floor(now / 1000) + 3600 * 5,
    renew_until: Math.floor(now / 1000) + 3600 * 24 * 6,
    renewable: true,
    seconds_remaining: Math.max(0, 3600 * 5 - Math.floor((Date.now() - now) / 1000)),
  };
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

const handlers = {};
