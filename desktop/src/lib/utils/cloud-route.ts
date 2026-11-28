import type { Connection } from "$lib/types";

export type CloudRouteMode =
  | "direct"
  | "jump"
  | "aws_ssm"
  | "gcp_iap"
  | "cloudflare"
  | "azure_bastion";

export type CloudRoute =
  | { mode: "direct" }
  | { mode: "jump"; host: string }
  | { mode: "aws_ssm"; region: string; profile: string }
  | { mode: "gcp_iap"; project: string; zone: string }
  | { mode: "cloudflare" }
  | { mode: "azure_bastion"; resourceGroup: string; bastionName: string };

export type RouteBadgeKind = "aws_ssm" | "gcp_iap" | "cloudflare" | "azure_bastion" | "jump" | "kerberos";

export interface RouteBadge {
  kind: RouteBadgeKind;
  label: "SSM" | "IAP" | "CF" | "AZ" | "Jump" | "KRB";
  tooltip: string;
  tone: "accent" | "neutral";
}

export const CLOUD_ROUTE_OPTIONS: Array<{
  value: CloudRouteMode;
  label: string;
  description: string;
}> = [
  { value: "direct", label: "Direct", description: "Connect directly over TCP" },
  { value: "jump", label: "SSH Jump / Bastion", description: "Tunnel via an SSH jump host (-J)" },
  { value: "aws_ssm", label: "AWS SSM", description: "AWS Systems Manager Session Manager (ssm://)" },
  { value: "gcp_iap", label: "GCP IAP", description: "Google Cloud Identity-Aware Proxy (iap://)" },
  { value: "cloudflare", label: "Cloudflare Access", description: "Zero-trust tunnel via cloudflared" },
  { value: "azure_bastion", label: "Azure Bastion", description: "Native Azure Bastion tunnel (az-bastion://)" },
];

/**
 * Parse a `Connection.bastion` string into a structured route matching
 * `crates/cli/src/services/transport/cloud.rs` (`CloudTransport::parse`).
 */
export function parseCloudRoute(bastion: string | null | undefined): CloudRoute {
  const s = (bastion ?? "").trim();
  if (!s) return { mode: "direct" };

  if (s.startsWith("ssm://")) {
    const rest = s.slice("ssm://".length);
    const qIdx = rest.indexOf("?");
    const regionPart = qIdx === -1 ? rest : rest.slice(0, qIdx);
    const queryPart = qIdx === -1 ? null : rest.slice(qIdx + 1);
    const region = regionPart.trim().replace(/^\/+|\/+$/g, "");
    let profile = "";
    if (queryPart !== null) {
      for (const pair of queryPart.split("&")) {
        const eq = pair.indexOf("=");
        if (eq !== -1) {
          const k = pair.slice(0, eq);
          const v = pair.slice(eq + 1).trim();
          if (k === "profile" && v) {
            profile = v;
          }
        }
      }
    }
    return { mode: "aws_ssm", region, profile };
  }

  if (s.startsWith("iap://")) {
    const rest = s.slice("iap://".length).replace(/^\/+|\/+$/g, "");
    const slash = rest.indexOf("/");
    const project = (slash === -1 ? rest : rest.slice(0, slash)).trim();
    const zone = (slash === -1 ? "" : rest.slice(slash + 1)).trim();
    if (project && zone) {
      return { mode: "gcp_iap", project, zone };
    }
    return { mode: "jump", host: s };
  }

  if (s === "cloudflared://" || s === "cf://" || s.startsWith("cloudflared://") || s.startsWith("cf://")) {
    return { mode: "cloudflare" };
  }

  if (s.startsWith("az-bastion://")) {
    const rest = s.slice("az-bastion://".length).replace(/^\/+|\/+$/g, "");
    const slash = rest.indexOf("/");
    const resourceGroup = (slash === -1 ? rest : rest.slice(0, slash)).trim();
    const bastionName = (slash === -1 ? "" : rest.slice(slash + 1)).trim();
    if (resourceGroup && bastionName) {
      return { mode: "azure_bastion", resourceGroup, bastionName };
    }
    return { mode: "jump", host: s };
  }

  return { mode: "jump", host: s };
}

/**
 * Serialize a structured route back into a `Connection.bastion` URI (or `null`
 * for direct connections), matching `CloudTransport::parse` 1-for-1.
 */
export function serializeCloudRoute(route: CloudRoute): string | null {
  switch (route.mode) {
    case "direct":
      return null;
    case "jump": {
      const host = route.host.trim();
      return host || null;
    }
    case "aws_ssm": {
      const region = route.region.trim().replace(/^\/+|\/+$/g, "");
      const profile = route.profile.trim();
      const base = `ssm://${region}`;
      return profile ? `${base}?profile=${profile}` : base;
    }
    case "gcp_iap": {
      const project = route.project.trim();
      const zone = route.zone.trim();
      if (!project || !zone) return null;
      return `iap://${project}/${zone}`;
    }
    case "cloudflare":
      return "cloudflared://";
    case "azure_bastion": {
      const resourceGroup = route.resourceGroup.trim();
      const bastionName = route.bastionName.trim();
      if (!resourceGroup || !bastionName) return null;
      return `az-bastion://${resourceGroup}/${bastionName}`;
    }
  }
}

/** Human-readable summary of a parsed route for collapsed modal headers and hints. */
export function describeCloudRoute(route: CloudRoute): string | null {
  switch (route.mode) {
    case "direct":
      return null;
    case "jump":
      return route.host.trim() ? `via ${route.host.trim()}` : null;
    case "aws_ssm": {
      const details = [route.region.trim(), route.profile.trim() ? `profile ${route.profile.trim()}` : ""].filter(
        Boolean,
      );
      return details.length > 0 ? `AWS SSM (${details.join(", ")})` : "AWS SSM";
    }
    case "gcp_iap":
      return route.project.trim() && route.zone.trim()
        ? `GCP IAP (${route.project.trim()}/${route.zone.trim()})`
        : "GCP IAP";
    case "cloudflare":
      return "Cloudflare Access";
    case "azure_bastion":
      return route.resourceGroup.trim() && route.bastionName.trim()
        ? `Azure Bastion (${route.resourceGroup.trim()}/${route.bastionName.trim()})`
        : "Azure Bastion";
  }
}

function transportBadge(
  bastion: string | null | undefined,
  bastionUser: string | null | undefined,
): RouteBadge | null {
  const route = parseCloudRoute(bastion);
  switch (route.mode) {
    case "direct":
      return null;
    case "aws_ssm": {
      const details = [route.region, route.profile ? `profile: ${route.profile}` : ""].filter(Boolean);
      return {
        kind: "aws_ssm",
        label: "SSM",
        tooltip: `AWS SSM Session Manager${details.length ? ` (${details.join(", ")})` : ""}`,
        tone: "accent",
      };
    }
    case "gcp_iap":
      return {
        kind: "gcp_iap",
        label: "IAP",
        tooltip: `GCP Identity-Aware Proxy (${route.project}/${route.zone})`,
        tone: "accent",
      };
    case "cloudflare":
      return {
        kind: "cloudflare",
        label: "CF",
        tooltip: "Cloudflare Access (cloudflared)",
        tone: "accent",
      };
    case "azure_bastion":
      return {
        kind: "azure_bastion",
        label: "AZ",
        tooltip: `Azure Bastion (${route.resourceGroup}/${route.bastionName})`,
        tone: "accent",
      };
    case "jump":
      return {
        kind: "jump",
        label: "Jump",
        tooltip: `Via jump host ${bastionUser ? `${bastionUser}@` : ""}${route.host}`,
        tone: "neutral",
      };
  }
}

const KERBEROS_BADGE: RouteBadge = {
  kind: "kerberos",
  label: "KRB",
  tooltip: "Kerberos (GSSAPI) authentication",
  tone: "neutral",
};

/**
 * Primary compact route badge for a connection (`SSM`, `IAP`, `CF`, `AZ`, `Jump`, or `KRB`).
 */
export function routeBadgeForConnection(
  conn: Pick<Connection, "bastion" | "bastion_user" | "use_kerberos">,
): RouteBadge | null {
  const transport = transportBadge(conn.bastion, conn.bastion_user);
  if (transport) return transport;
  if (conn.use_kerberos) return KERBEROS_BADGE;
  return null;
}

/**
 * All compact route/auth badges to display on a host row (for example both `KRB`
 * and `Jump` on an interactive Kerberos bastion host).
 */
export function routeBadgesForConnection(
  conn: Pick<Connection, "bastion" | "bastion_user" | "use_kerberos">,
): RouteBadge[] {
  const badges: RouteBadge[] = [];
  if (conn.use_kerberos) badges.push(KERBEROS_BADGE);
  const transport = transportBadge(conn.bastion, conn.bastion_user);
  if (transport) badges.push(transport);
  return badges;
}
