import type { AiPolicy, AiTier } from "$lib/types";

export type TabId = "general" | "approvals" | "guardrails" | "budgets";

export type DraftPolicy = AiPolicy & { allow_tunnels: boolean };

export const PROFILES: Array<{
  id: AiPolicy["profile"];
  label: string;
  summary: string;
}> = [
  {
    id: "observe",
    label: "Observe",
    summary: "Read-only inspection. All write/edit tools are blocked.",
  },
  {
    id: "operate",
    label: "Operate",
    summary: "Reads allowed; changes require human approval.",
  },
  {
    id: "oncall",
    label: "On-call",
    summary: "Higher budgets and longer sessions with out-of-band approval.",
  },
  {
    id: "yolo",
    label: "YOLO (Autonomous)",
    summary: "Runs reads and changes with no approval prompts or notifications (hard deny rules still apply).",
  },
];

export const TIER_OPTIONS: Array<{ value: AiTier; label: string; description: string }> = [
  {
    value: "out-of-band",
    label: "This app or bssh ai approve",
    description: "Prompt outside the agent client (recommended)",
  },
  {
    value: "in-client",
    label: "In the agent's client",
    description: "Confirm low-risk reversible actions inside MCP client",
  },
  {
    value: "two-person",
    label: "Two approvals",
    description: "Require two separate human approvals (Teams)",
  },
];

export const REDACT_OPTIONS = [
  { value: "default", label: "Default patterns", description: "Mask keys, tokens, passwords and headers" },
  { value: "off", label: "Off", description: "Do not scan output for secret patterns" },
];

export const TTL_PRESETS = ["30m", "1h", "2h", "4h", "8h", "24h"];

export function clonePolicy(p: AiPolicy): DraftPolicy {
  return {
    profile: p.profile,
    scope: { tags: [...p.scope.tags], hosts: [...p.scope.hosts] },
    approval: {
      default: p.approval.default,
      in_client: [...p.approval.in_client],
      two_person: [...p.approval.two_person],
      two_person_hosts: [...p.approval.two_person_hosts],
    },
    read_paths: [...p.read_paths],
    write_paths: [...p.write_paths],
    deny_paths: [...p.deny_paths],
    deny: [...p.deny],
    budgets: { ...p.budgets },
    redact: { ...p.redact },
    allow_tunnels: Boolean(p.allow_tunnels),
  };
}

export function parseDurationValid(raw: string): boolean {
  const s = raw.trim();
  if (!s) return false;
  if (/^\d+$/.test(s)) return Number(s) > 0;
  const parts = s.match(/^(\d+[smhd])+$/);
  if (!parts) return false;
  let total = 0;
  for (const m of s.matchAll(/(\d+)([smhd])/g)) {
    const n = Number(m[1]);
    const mult = m[2] === "s" ? 1 : m[2] === "m" ? 60 : m[2] === "h" ? 3600 : 86400;
    total += n * mult;
  }
  return total > 0;
}

export function addItem(list: string[], raw: string): string[] {
  const parts = raw
    .split(",")
    .map((s) => s.trim())
    .filter(Boolean);
  if (parts.length === 0) return list;
  const next = [...list];
  for (const p of parts) {
    if (!next.includes(p)) next.push(p);
  }
  return next;
}

export function removeItem(list: string[], value: string): string[] {
  return list.filter((x) => x !== value);
}
