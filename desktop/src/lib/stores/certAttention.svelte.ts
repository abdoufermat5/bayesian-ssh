import { invoke } from "@tauri-apps/api/core";
import { isUiHidden } from "$lib/stores/poll";
import type { EnvCertExpiryNotice } from "$lib/types";
import {
  CERT_ATTENTION,
  CERT_ATTENTION_PREFIX,
  raiseAttention,
  resolveAttention,
  resolveAttentionPrefix,
} from "$lib/stores/attention.svelte";

/** Check active-environment SSH user certificates at most once per minute while visible. */
const POLL_MS = 60_000;

let pollTimer: number | undefined;
let running = false;
let busy = false;
let shouldWarnFn: (() => boolean) | null = null;
const raisedCertPaths = new Set<string>();

export function formatCertTtl(secs: number): string {
  const abs = Math.max(0, Math.floor(Math.abs(secs)));
  if (abs >= 86400) {
    const d = Math.floor(abs / 86400);
    const h = Math.floor((abs % 86400) / 3600);
    return h > 0 ? `${d}d ${h}h` : `${d}d`;
  }
  if (abs >= 3600) {
    const h = Math.floor(abs / 3600);
    const m = Math.floor((abs % 3600) / 60);
    return m > 0 ? `${h}h ${m}m` : `${h}h`;
  }
  if (abs >= 60) {
    return `${Math.floor(abs / 60)}m`;
  }
  return `${abs}s`;
}

function keyDisplayName(notice: EnvCertExpiryNotice): string {
  const base = notice.key_path.split(/[\\/]/).filter(Boolean).pop();
  return base || notice.key_id || notice.key_path;
}

function formatHostList(names: string[]): string {
  if (names.length === 0) return "active environment";
  if (names.length <= 2) return names.join(", ");
  return `${names[0]}, ${names[1]} +${names.length - 2} more`;
}

function applyNotices(notices: EnvCertExpiryNotice[]) {
  const activeCertPaths = new Set<string>();

  for (const notice of notices) {
    activeCertPaths.add(notice.cert_path);
    raisedCertPaths.add(notice.cert_path);

    const keyLabel = keyDisplayName(notice);
    const hostsLabel = formatHostList(notice.connection_names);
    const principalsLabel = notice.principals.length > 0 ? notice.principals.join(", ") : "any";
    const ttl = formatCertTtl(notice.seconds_remaining);

    const title = notice.expired
      ? `SSH certificate expired (${keyLabel} · ${ttl} ago)`
      : `SSH certificate expiring soon (${keyLabel} · ${ttl} left)`;

    const bodyParts = [
      `Used by: ${hostsLabel}`,
      notice.key_id ? `Key ID: ${notice.key_id}` : null,
      `Principals: ${principalsLabel}`,
    ].filter(Boolean);

    raiseAttention({
      id: CERT_ATTENTION.expiry(notice.cert_path),
      severity: notice.expired ? "error" : "warning",
      title,
      body: bodyParts.join(" · "),
      action: { label: "View keys", tab: "keys" },
      dismissible: !notice.expired,
    });
  }

  for (const existingPath of [...raisedCertPaths]) {
    if (!activeCertPaths.has(existingPath)) {
      resolveAttention(CERT_ATTENTION.expiry(existingPath));
      raisedCertPaths.delete(existingPath);
    }
  }
}

/** Clear all active certificate expiry notices (e.g. when switching environments). */
export function resetCertExpiryAttention() {
  resolveAttentionPrefix(CERT_ATTENTION_PREFIX);
  raisedCertPaths.clear();
}

/** Run one active-environment certificate expiry check. Never throws. */
export async function refreshCertExpiryAttention(): Promise<void> {
  if (shouldWarnFn && !shouldWarnFn()) {
    resetCertExpiryAttention();
    return;
  }
  if (busy) return;
  if (isUiHidden()) return;
  busy = true;
  try {
    const notices = (await invoke<EnvCertExpiryNotice[]>("check_env_cert_expiry")) ?? [];
    if (shouldWarnFn && !shouldWarnFn()) {
      resetCertExpiryAttention();
      return;
    }
    applyNotices(notices);
  } catch (e) {
    console.warn("cert expiry check failed", e);
  } finally {
    busy = false;
  }
}

export function startCertExpiryMonitoring(options?: { shouldWarn?: () => boolean }) {
  if (options?.shouldWarn !== undefined) {
    shouldWarnFn = options.shouldWarn;
  }
  if (!running) {
    running = true;
    pollTimer = window.setInterval(() => {
      if (isUiHidden()) return;
      void refreshCertExpiryAttention();
    }, POLL_MS);
    document.addEventListener("visibilitychange", onCertVisibility);
  }
  void refreshCertExpiryAttention();
}

function onCertVisibility() {
  if (!running || isUiHidden()) return;
  void refreshCertExpiryAttention();
}

export function stopCertExpiryMonitoring() {
  running = false;
  window.clearInterval(pollTimer);
  pollTimer = undefined;
  document.removeEventListener("visibilitychange", onCertVisibility);
}
