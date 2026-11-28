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

/** Matches ASCII C0 controls, DEL, and C1 controls. */
// eslint-disable-next-line no-control-regex
const CONTROL_CHAR_RE = /[\u0000-\u001f\u007f-\u009f]/;

/**
 * Validate and normalize a remote POSIX path.
 * Rejects control characters, non-absolute paths, and `..` traversal segments.
 */
export function sanitizeRemoteAbsolutePath(rawPath: string): string | null {
  if (!rawPath || CONTROL_CHAR_RE.test(rawPath)) return null;
  if (!rawPath.startsWith("/")) return null;
  const rawSegments = rawPath.split("/");
  if (rawSegments.some((seg) => seg === "..")) return null;
  const cleanSegments = rawSegments.filter((seg) => seg.length > 0 && seg !== ".");
  return cleanSegments.length === 0 ? "/" : `/${cleanSegments.join("/")}`;
}

/**
 * Returns true if `path` is safe to pass as an initial SFTP directory (`~` or a
 * sanitized absolute POSIX path).
 */
export function isSafeRemotePath(path: string | null | undefined): path is string {
  if (!path || CONTROL_CHAR_RE.test(path)) return false;
  if (path === "~") return true;
  if (path.startsWith("~/")) {
    const rest = path.slice(2);
    return !rest.split("/").some((seg) => seg === "..");
  }
  return sanitizeRemoteAbsolutePath(path) !== null;
}

/**
 * Parse an OSC 7 payload (`file://<hostname>/path/to/dir`) into a sanitized
 * absolute remote path. Strictly rejects control characters, non-file URIs,
 * malformed percent-encoding, non-absolute paths, and `..` traversal segments.
 */
export function parseOsc7Cwd(payload: string): string | null {
  if (!payload || CONTROL_CHAR_RE.test(payload)) return null;
  const trimmed = payload.trim();
  if (!trimmed.toLowerCase().startsWith("file://")) return null;
  const rest = trimmed.slice("file://".length);
  const slashIdx = rest.indexOf("/");
  if (slashIdx < 0) return null;
  const host = rest.slice(0, slashIdx);
  if (/[\s/\\]/.test(host) || CONTROL_CHAR_RE.test(host)) return null;
  const rawPath = rest.slice(slashIdx);
  let decoded: string;
  try {
    decoded = decodeURIComponent(rawPath);
  } catch {
    return null;
  }
  return sanitizeRemoteAbsolutePath(decoded);
}

export type Osc133Event =
  | { kind: "prompt-start" }
  | { kind: "command-start" }
  | { kind: "output-start" }
  | { kind: "command-done"; exitCode: number | null };

/**
 * Parse an OSC 133 shell-integration payload:
 * - `A` (`prompt-start`)
 * - `B` (`command-start`)
 * - `C` (`output-start`)
 * - `D` or `D;<exitCode>` (`command-done`)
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
      return { kind: "output-start" };
    case "D": {
      let exitCode: number | null = null;
      const first = rest[0];
      if (first !== undefined && /^-?\d+$/.test(first)) {
        const parsed = Number.parseInt(first, 10);
        if (Number.isFinite(parsed)) exitCode = parsed;
      } else {
        for (const param of rest) {
          const match = /^err=(-?\d+)$/.exec(param);
          if (match) {
            const parsed = Number.parseInt(match[1], 10);
            if (Number.isFinite(parsed)) {
              exitCode = parsed;
              break;
            }
          }
        }
      }
      return { kind: "command-done", exitCode };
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
