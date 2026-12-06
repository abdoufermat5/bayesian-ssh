export interface BatchExecHostResult {
  connection_id: string;
  name: string;
  host: string;
  user: string;
  is_production: boolean;
  stdout: string;
  stderr: string;
  exit_code: number;
  success: boolean;
  duration_ms: number;
}

export interface EnvStatus {
  ssh_agent_available: boolean;
  ssh_auth_sock: string | null;
  kerberos_available: boolean;
  warnings: string[];
}

export interface BatchRunRecord {
  id: string;
  timestamp: number;
  command: string;
  hostIds?: string[];
  targetCount: number;
  dryRun: boolean;
  results: BatchExecHostResult[];
  durationMs: number;
}

export interface CommandTemplate {
  id: string;
  name: string;
  command: string;
}

export type BatchTabId = "execute" | "history" | "templates";
export type OutputTab = "all" | "stdout" | "stderr";
export type ExportFormat = "md" | "csv" | "json" | "txt";

export const DEFAULT_TEMPLATES: CommandTemplate[] = [
  { id: "uptime", name: "Uptime", command: "uptime" },
  { id: "disk", name: "Disk usage", command: "df -h" },
  { id: "memory", name: "Memory", command: "free -m" },
  { id: "load", name: "Load average", command: "cat /proc/loadavg" },
  { id: "users", name: "Logged-in users", command: "w" },
  {
    id: "docker",
    name: "Containers",
    command: "docker ps --format 'table {{.Names}}\t{{.Status}}\t{{.Image}}'",
  },
  { id: "services", name: "Failed services", command: "systemctl --failed" },
  { id: "ssh-ver", name: "SSH version", command: "ssh -V 2>&1" },
];

export const BUILTIN_TEMPLATE_IDS = new Set(DEFAULT_TEMPLATES.map((t) => t.id));

export const EXPORT_OPTIONS = [
  { value: "md", label: "Markdown" },
  { value: "csv", label: "CSV" },
  { value: "json", label: "JSON" },
  { value: "txt", label: "Plain text" },
];

export function loadStoredTemplates(): CommandTemplate[] {
  try {
    const raw = localStorage.getItem("bayesian-ssh-batch-templates");
    const parsed: unknown = raw ? JSON.parse(raw) : [];
    const custom = Array.isArray(parsed) ? (parsed as CommandTemplate[]) : [];
    return [...DEFAULT_TEMPLATES, ...custom.filter((t) => !BUILTIN_TEMPLATE_IDS.has(t.id))];
  } catch {
    return [...DEFAULT_TEMPLATES];
  }
}

export function saveStoredTemplates(templates: CommandTemplate[]): void {
  try {
    const custom = templates.filter((t) => !BUILTIN_TEMPLATE_IDS.has(t.id));
    localStorage.setItem("bayesian-ssh-batch-templates", JSON.stringify(custom));
  } catch {}
}

export function buildExportContent(
  exportFormat: ExportFormat,
  command: string,
  dryRun: boolean,
  results: BatchExecHostResult[],
): string {
  if (exportFormat === "json") {
    return JSON.stringify({ command, dryRun, results }, null, 2);
  }
  if (exportFormat === "csv") {
    const esc = (s: string) => {
      const raw = s ?? "";
      const safe = /^[\t\r]*[=+\-@]/.test(raw) ? `'${raw}` : raw;
      return `"${safe.replace(/"/g, '""')}"`;
    };
    const lines = ["name,host,user,exit_code,duration_ms,success,stdout,stderr"];
    for (const r of results) {
      lines.push(
        [
          esc(r.name),
          esc(r.host),
          esc(r.user),
          r.exit_code,
          r.duration_ms,
          r.success,
          esc(r.stdout),
          esc(r.stderr),
        ].join(","),
      );
    }
    return lines.join("\n");
  }
  if (exportFormat === "txt") {
    return results
      .map(
        (r) =>
          `=== ${r.name} (${r.user}@${r.host}) ===\nexit: ${r.exit_code} | duration: ${r.duration_ms}ms | success: ${r.success}\n\nSTDOUT:\n${r.stdout || "(none)"}\n\nSTDERR:\n${r.stderr || "(none)"}\n`,
      )
      .join("\n------------------------------------------------------------\n\n");
  }
  const rows = results
    .map(
      (r) =>
        `| ${r.name} | \`${r.user}@${r.host}\` | ${r.exit_code} | ${r.duration_ms}ms | ${r.success ? "Passed" : "Failed"} |`,
    )
    .join("\n");
  return `# Batch Execution Report: \`${command}\`\n\n- Mode: ${dryRun ? "Dry Run (Preview)" : "Live Execution"}\n- Total Hosts: ${results.length}\n- Timestamp: ${new Date().toISOString()}\n\n| Host | Target | Exit Code | Latency | Status |\n|---|---|---|---|---|\n${rows}`;
}

export function downloadExportFile(exportFormat: ExportFormat, content: string): void {
  const blob = new Blob([content], { type: "text/plain;charset=utf-8" });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = `batch_${new Date().toISOString().slice(0, 19).replace(/[:.]/g, "-")}.${exportFormat}`;
  a.click();
  URL.revokeObjectURL(url);
}

export function formatCopyOutput(r: BatchExecHostResult): string {
  return `Host: ${r.name} (${r.user}@${r.host})\nExit Code: ${r.exit_code}\n\nSTDOUT:\n${r.stdout}\n\nSTDERR:\n${r.stderr}`;
}
