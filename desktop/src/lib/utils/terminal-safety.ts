import type { Connection } from "$lib/types";

/** Patterns that indicate an SSH/bastion/Kerberos/sudo interactive auth prompt. */
const AUTH_PROMPT_RE =
  /(?:password|passphrase|verification code|one[- ]time|otp|authenticator|yubikey|touch your|enter pin|token:|mfa|kinit|bastion.*(?:select|choose|login|auth))/i;

/** Returns true if stripped PTY output looks like an interactive auth or bastion prompt. */
export function looksLikeInteractiveAuthPrompt(strippedText: string): boolean {
  if (!strippedText) return false;
  // Check only the tail (last 240 chars) so old scrollback doesn't false-trigger.
  const tail = strippedText.slice(-240);
  return AUTH_PROMPT_RE.test(tail);
}

/** Returns true if a connection appears to be a production host (by tag or name). */
export function isProductionHost(conn: Connection | undefined): boolean {
  if (!conn) return false;
  if (
    conn.tags?.some((t) => {
      const lower = t.toLowerCase();
      return lower === "prod" || lower === "production" || lower === "prd";
    })
  ) {
    return true;
  }
  return /(?:^|[-_.])(prod|production)(?:$|[-_.0-9])/i.test(conn.name);
}

/** Returns true if the connection traverses a bastion or uses Kerberos auth. */
export function isBastionOrKerberos(conn: Connection | undefined): boolean {
  return Boolean(conn?.bastion || conn?.use_kerberos);
}

/**
 * Parse an OSC 7 payload (`file://<hostname>/path/to/dir`) into a remote path.
 * Returns null for malformed or non-file URIs.
 */
export function parseOsc7Cwd(payload: string): string | null {
  const trimmed = payload.trim();
  if (!trimmed.toLowerCase().startsWith("file://")) return null;
  const rest = trimmed.slice("file://".length);
  const slashIdx = rest.indexOf("/");
  if (slashIdx < 0) return null;
  const rawPath = rest.slice(slashIdx);
  try {
    const decoded = decodeURIComponent(rawPath);
    return decoded.startsWith("/") ? decoded : null;
  } catch {
    return rawPath.startsWith("/") ? rawPath : null;
  }
}

export type Osc133Event =
  | { kind: "prompt-start" }
  | { kind: "command-start" }
  | { kind: "command-exec" }
  | { kind: "command-done"; exitCode: number | null };

/**
 * Parse an OSC 133 shell-integration payload (`A`, `B`, `C`, `D` or `D;<exitCode>`).
 */
export function parseOsc133(payload: string): Osc133Event | null {
  const trimmed = payload.trim();
  if (!trimmed) return null;
  const [code, ...rest] = trimmed.split(";");
  switch (code) {
    case "A":
      return { kind: "prompt-start" };
    case "B":
      return { kind: "command-start" };
    case "C":
      return { kind: "command-exec" };
    case "D": {
      const exitStr = rest[0];
      const parsed = exitStr !== undefined && /^-?\d+$/.test(exitStr) ? Number.parseInt(exitStr, 10) : null;
      return { kind: "command-done", exitCode: Number.isFinite(parsed) ? parsed : null };
    }
    default:
      return null;
  }
}

export interface OutputTriggerRule {
  id: string;
  label: string;
  pattern: RegExp;
  severity: "error" | "warn" | "info";
}

export const DEFAULT_OUTPUT_TRIGGERS: OutputTriggerRule[] = [
  { id: "fatal", label: "Fatal error", pattern: /\b(?:FATAL|PANIC|SEGFAULT|Out of memory|OOM-killer)\b/, severity: "error" },
  { id: "oom", label: "Permission denied", pattern: /\bPermission denied\b/, severity: "warn" },
];

export interface OutputTriggerMatch {
  ruleId: string;
  label: string;
  severity: "error" | "warn" | "info";
  snippet: string;
}

/** Passively scan stripped PTY output against trigger rules. */
export function matchOutputTriggers(
  strippedText: string,
  rules: OutputTriggerRule[] = DEFAULT_OUTPUT_TRIGGERS,
): OutputTriggerMatch | null {
  if (!strippedText) return null;
  for (const rule of rules) {
    const match = rule.pattern.exec(strippedText);
    if (match) {
      const start = Math.max(0, match.index - 24);
      const end = Math.min(strippedText.length, match.index + match[0].length + 48);
      const snippet = strippedText.slice(start, end).replace(/\s+/g, " ").trim();
      return {
        ruleId: rule.id,
        label: rule.label,
        severity: rule.severity,
        snippet,
      };
    }
  }
  return null;
}
