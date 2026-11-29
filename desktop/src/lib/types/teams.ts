// ── bssh Teams (crates/gui/src/commands/teams.rs) ──────────────────────────

export interface TeamsIdentity {
  email: string;
  server_url: string;
  device_id: string;
}

export interface TeamSummary {
  team_id: string;
  /** The team's inventory source; its connections carry this source_id. */
  source_id: string;
  name: string;
  hosts: number;
  last_sync_at?: string;
}

export interface TeamsStatus {
  identity?: TeamsIdentity;
  unlocked: boolean;
  fingerprint?: string;
  teams: TeamSummary[];
}

export interface TeamSyncReport {
  team_id: string;
  name?: string;
  waiting_for_key: boolean;
  pulled: number;
  pushed: number;
  conflicts_resolved: number;
  audit_uploaded: number;
  dropped_edits: number;
  rejected: string[];
  unreadable: number;
  rotated_to?: number;
  rotation_required: boolean;
  errors: string[];
  hosts_added: number;
  hosts_updated: number;
  hosts_stale: number;
}

export interface TeamSyncResult {
  team: string;
  result?: TeamSyncReport;
  error?: string;
}

export interface TeamInvite {
  email: string;
  expires_at: string;
  token: string;
  admin_fingerprint: string;
  server_url: string;
  /** The server mailed the token too; it is still returned as a fallback. */
  emailed: boolean;
}

/**
 * Why `teams_init` didn't finish. A mailed code means ask for it and retry
 * with `emailCode`; a rejected one comes with a freshly mailed code.
 */
export type TeamsInitError =
  | { kind: "email_code_sent"; email: string; expires_in_secs: number }
  | { kind: "email_code_rejected"; email: string }
  | { kind: "failed"; message: string };

export interface EmailCodeResult {
  expires_in_secs: number;
}

export interface TeamJoin {
  team_id: string;
  name: string;
  my_fingerprint: string;
}

export interface TeamDevice {
  name: string;
  fingerprint: string;
}

export interface TeamPendingDevice {
  email: string;
  device: TeamDevice;
}

/** A pending invite, as its team's admin sees it (no token). */
export interface TeamPendingInvite {
  email: string;
  role: "admin" | "member";
  expires_at: string;
}

export interface TeamMember {
  email: string;
  role: "admin" | "member";
  devices: TeamDevice[];
}

export interface TeamAuditLine {
  occurred_at: string;
  received_at: string;
  kind: "session_start" | "session_end" | "vault_read" | "vault_write";
  who: string;
  device_name: string;
  host?: string;
  client_ip?: string;
  check: "valid" | "bad_signature" | "unknown_device" | "wrong_team";
}

export interface TeamAudit {
  lines: TeamAuditLine[];
  chains: number;
  /** Events of the whole log that verified, not just the listed ones. */
  verified_events: number;
  problems: string[];
  invalid_events: number;
  /** The list holds every matching event (the verification covers the whole log either way). */
  complete: boolean;
  clean: boolean;
}

// ── bssh Teams, UX phase 1 contract (backend: crates/gui/src/commands/teams.rs) ──

export type TeamRole = "admin" | "member";

/**
 * `teams_attention()` (needs Teams unlocked; one network round per team).
 * What needs a human for each local team.
 */
export interface TeamAttention {
  team_id: string;
  role: TeamRole;
  /** Devices waiting for the key; always 0 for members (they must not see this). */
  pending_devices: number;
  /** This device has no team key yet: an admin must grant it. */
  waiting_for_key: boolean;
  /** This account was removed from the team; it can no longer sync. */
  removed: boolean;
}

/** `teams_billing(team)`: the team's plan and seats (server `BillingInfo`). */
export interface TeamBillingInfo {
  /** False on a server without billing: `seat_limit` is fixed. */
  billing_enabled: boolean;
  plan: "free" | "team";
  free_seats: number;
  paid_seats: number;
  /** What invites are checked against: members plus pending invites. */
  seat_limit: number;
  seats_used: number;
  /** Stripe's subscription status (active, past_due, canceled…). */
  status: string | null;
  interval: "month" | "year" | null;
  current_period_end: string | null;
  cancel_at_period_end: boolean;
  /** More members than the free seats and no active subscription: changes are refused. */
  read_only: boolean;
  /** Set when the server has organizations: seats are counted for this organization. */
  org_id?: string | null;
}

/** `teams_orgs()` / `teams_org(org)`: an organization (backend `OrgDto`). It has no name: label it by its owners. */
export interface OrgSummary {
  org_id: string;
  short_id: string;
  /** The owners' emails, e.g. "ana@example.com, bo@example.com". */
  label: string;
  my_role: "owner" | "member";
  owners: { account_id: string; email: string }[];
  /** `name` is the local name when this machine knows the team. */
  teams: { team_id: string; name: string | null; short_id: string }[];
  created_at: string;
}

export interface TeamPreviewDevice {
  email: string;
  name: string;
  fingerprint: string;
  /** This admin machine approved this device (granted it a key). */
  approved: boolean;
}

/**
 * `teams_remove_preview({ team, email })`: what removing a member would do,
 * computed before anything changes. Rotation only wraps the new key to
 * approved devices; any `blocking` device makes the rotation fail.
 */
export interface TeamRemovePreview {
  email: string;
  /** Devices of the member being removed. */
  removed_devices: TeamPreviewDevice[];
  /** Key version after rotation (current + 1). */
  next_key_version: number;
  /** Remaining devices that will receive the new key. */
  recipients: TeamPreviewDevice[];
  /** Remaining devices this machine never approved: rotation would stop. */
  blocking: TeamPreviewDevice[];
  /** Team hosts the removed member has already synced (they keep copies). */
  shared_hosts: number;
}
