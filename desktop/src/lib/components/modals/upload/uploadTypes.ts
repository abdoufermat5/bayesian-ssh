import type { Connection, HostUploadResult } from "$lib/types";

export type RowStatus = "queued" | "uploading" | "done" | "failed" | "cancelled";

export interface UploadRow {
  localPath: string;
  connectionId: string;
  name: string;
  host: string;
  status: RowStatus;
  bytesDone: number;
  bytesTotal: number | null;
  /** Bytes per second, measured from the first progress event. */
  speed: number;
  startedAt: number | null;
  viaScp: boolean;
  error: string | null;
  files: number;
  bytes: number;
  remotePath: string | null;
  elapsedMs: number;
}

export interface HostSummary {
  total: number;
  done: number;
  failed: number;
  cancelled: number;
}

export interface UploadGroup {
  path: string;
  rows: UploadRow[];
}

export interface OverallProgress {
  done: number;
  total: number;
  known: number;
  pct: number | null;
}

export const rowKey = (localPath: string, connectionId: string) => `${localPath}\u0000${connectionId}`;

export function createUploadRow(
  connections: Connection[],
  localPath: string,
  connectionId: string,
): UploadRow {
  const conn = connections.find((c) => c.id === connectionId);
  return {
    localPath,
    connectionId,
    name: conn?.name ?? connectionId,
    host: conn?.host ?? "",
    status: "queued",
    bytesDone: 0,
    bytesTotal: null,
    speed: 0,
    startedAt: null,
    viaScp: false,
    error: null,
    files: 0,
    bytes: 0,
    remotePath: null,
    elapsedMs: 0,
  };
}

export function fromHostUploadResult(result: HostUploadResult): Partial<UploadRow> {
  return {
    name: result.name,
    host: result.host,
    status: result.ok ? "done" : "failed",
    error: result.error ?? null,
    files: result.files,
    bytes: result.bytes,
    viaScp: result.viaScp,
    remotePath: result.remotePath,
    elapsedMs: result.elapsedMs,
    bytesDone: result.bytes,
    bytesTotal: result.bytes > 0 ? result.bytes : null,
  };
}

/**
 * Per-host rollup. There is one row per (file, host), so counting rows would
 * report "4 hosts" for 2 files × 2 hosts. A host is done once every file
 * reached it, failed if any file failed, cancelled if any file was cancelled.
 */
export function computeHostSummary(rowList: UploadRow[]): HostSummary {
  const byHost = new Map<string, RowStatus[]>();
  for (const row of rowList) {
    const list = byHost.get(row.connectionId);
    if (list) list.push(row.status);
    else byHost.set(row.connectionId, [row.status]);
  }
  let done = 0;
  let failed = 0;
  let cancelled = 0;
  for (const statuses of byHost.values()) {
    if (statuses.includes("failed")) failed++;
    else if (statuses.includes("cancelled")) cancelled++;
    else if (statuses.every((s) => s === "done")) done++;
  }
  return { total: byHost.size, done, failed, cancelled };
}

/** Rows grouped by local path (display order follows the job order). */
export function computeGroups(
  rowList: UploadRow[],
  jobPaths: string[],
  jobConnectionIds: string[],
): UploadGroup[] {
  const byPath = new Map<string, UploadRow[]>();
  for (const row of rowList) {
    const list = byPath.get(row.localPath);
    if (list) list.push(row);
    else byPath.set(row.localPath, [row]);
  }
  const connOrder = new Map(jobConnectionIds.map((id, i) => [id, i]));
  const pathOrder = new Map(jobPaths.map((p, i) => [p, i]));
  return Array.from(byPath.entries())
    .map(([path, list]) => ({
      path,
      rows: list.sort(
        (a, b) =>
          (connOrder.get(a.connectionId) ?? Number.MAX_SAFE_INTEGER) -
            (connOrder.get(b.connectionId) ?? Number.MAX_SAFE_INTEGER) ||
          a.name.localeCompare(b.name),
      ),
    }))
    .sort(
      (a, b) =>
        (pathOrder.get(a.path) ?? Number.MAX_SAFE_INTEGER) -
        (pathOrder.get(b.path) ?? Number.MAX_SAFE_INTEGER),
    );
}

/** Aggregate progress across rows whose total size is known. */
export function computeOverallProgress(rowList: UploadRow[]): OverallProgress {
  let done = 0;
  let total = 0;
  let known = 0;
  for (const row of rowList) {
    done += row.bytesDone;
    if (row.bytesTotal && row.bytesTotal > 0) {
      total += row.bytesTotal;
      known += 1;
    }
  }
  return {
    done,
    total,
    known,
    pct: total > 0 ? Math.min(100, Math.round((done / total) * 100)) : null,
  };
}

export function percentOf(row: UploadRow): number | null {
  if (!row.bytesTotal || row.bytesTotal <= 0) return null;
  return Math.min(100, Math.round((row.bytesDone / row.bytesTotal) * 100));
}

export function statusClass(status: RowStatus): string {
  if (status === "done") return "text-success";
  if (status === "failed") return "text-error";
  if (status === "cancelled") return "text-muted";
  if (status === "uploading") return "text-accent";
  return "text-faint";
}

export function barClass(status: RowStatus): string {
  if (status === "done") return "bg-success";
  if (status === "failed") return "bg-error";
  if (status === "cancelled") return "bg-faint";
  if (status === "uploading") return "bg-accent";
  return "bg-transparent";
}

export function statusLabel(status: RowStatus): string {
  if (status === "done") return "Done";
  if (status === "failed") return "Failed";
  if (status === "cancelled") return "Cancelled";
  if (status === "uploading") return "Uploading";
  return "Queued";
}
