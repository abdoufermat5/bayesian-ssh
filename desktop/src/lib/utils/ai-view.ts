import type { AiReportFormat, AiRun } from "$lib/types";

export const INSTALL_CMD = "bssh ai install claude-code";

export const FORMATS: { id: AiReportFormat; label: string }[] = [
  { id: "txt", label: "Text (.txt)" },
  { id: "md", label: "Markdown (.md)" },
  { id: "html", label: "HTML (.html)" },
  { id: "pdf", label: "PDF (.pdf)" },
  { id: "json", label: "JSON (.json)" },
];

export function runStatus(run: AiRun): { label: string; live: boolean; title: string } {
  if (run.ended !== null) return { label: "Ended", live: false, title: run.ended };
  if (!run.connected) return { label: "Disconnected", live: false, title: "The run's process closed its socket" };
  if (run.paused) return { label: "Paused", live: false, title: run.pause_reason ?? "Paused by the circuit breaker" };
  return { label: "Active", live: true, title: "Connected" };
}
