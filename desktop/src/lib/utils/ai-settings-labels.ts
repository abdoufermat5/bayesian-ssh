import type { AiPolicy, AiTier } from "$lib/types";

export const TIER_LABEL: Record<AiTier, string> = {
  "in-client": "In the agent's client",
  "out-of-band": "This app or bssh ai approve",
  "two-person": "Two approvals",
};

export const PROFILE_LABEL: Record<AiPolicy["profile"], string> = {
  observe: "Observe",
  operate: "Operate",
  oncall: "On-call",
  yolo: "YOLO",
};

export const PROFILE_DESC: Record<AiPolicy["profile"], string> = {
  observe: "Read-only tools",
  operate: "Changes need approval",
  oncall: "Unattended with remote approval",
  yolo: "Autonomous (no approval prompts; hard denies still active)",
};

export const TIMEOUT_PRESETS = [
  { label: "1 min", secs: 60 },
  { label: "5 min", secs: 300 },
  { label: "10 min", secs: 600 },
  { label: "15 min", secs: 900 },
  { label: "30 min", secs: 1800 },
];
