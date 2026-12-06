import type { Connection } from "$lib/types";
import { parseCloudRoute } from "$lib/utils/cloud-route";

/**
 * Split a stored bastion (`host`, `host:port`, `[v6]` or `[v6]:port`) the way
 * Rust `split_bastion` does: the destination ssh accepts, plus an explicit port
 * only when one is stored.
 */
function splitBastion(bastion: string): { host: string; port?: number } {
  const validPort = (value: string): number | undefined => {
    const port = Number(value);
    return Number.isInteger(port) && port > 0 && port <= 65535 ? port : undefined;
  };

  if (bastion.startsWith("[")) {
    const end = bastion.indexOf("]");
    if (end === -1) return { host: bastion };
    const host = bastion.slice(0, end + 1);
    const rest = bastion.slice(end + 1);
    return { host, port: rest.startsWith(":") ? validPort(rest.slice(1)) : undefined };
  }
  // An unbracketed IPv6 address never carries a port here.
  if (bastion.split(":").length > 2) return { host: bastion };
  const colon = bastion.indexOf(":");
  if (colon === -1) return { host: bastion };
  const port = validPort(bastion.slice(colon + 1));
  return port === undefined ? { host: bastion } : { host: bastion.slice(0, colon), port };
}

function shellQuote(value: string): string {
  return /^[A-Za-z0-9/._:@-]+$/.test(value) ? value : `'${value.replace(/'/g, "'\\''")}'`;
}

function proxyQuote(value: string): string {
  return shellQuote(value).replace(/%/g, "%%");
}

/** Mirrors Rust `Connection::to_ssh_command` + `CloudTransport::proxy_command`. */
export function toSshCommand(conn: Connection): string {
  let cmd = conn.use_kerberos ? "ssh -t " : "ssh ";
  // Agent forwarding is a per-connection opt-in; the Kerberos TGT (-K) is separate.
  if (conn.forward_agent) cmd += "-A ";
  if (conn.use_kerberos) cmd += "-K ";

  if (conn.key_path) {
    cmd += `-i ${shellQuote(conn.key_path)} `;
  }

  const target = shellQuote(`${conn.user}@${conn.host}`);

  if (conn.bastion) {
    const route = parseCloudRoute(conn.bastion);
    if (route.mode === "aws_ssm") {
      const safeHost = shellQuote(conn.host) === conn.host ? "%h" : proxyQuote(conn.host);
      let proxy = `aws ssm start-session --target ${safeHost} --document-name AWS-StartSSHSession --parameters portNumber=%p`;
      if (route.region) proxy += ` --region ${proxyQuote(route.region)}`;
      if (route.profile) proxy += ` --profile ${proxyQuote(route.profile)}`;
      cmd += `-o ${shellQuote(`ProxyCommand=${proxy}`)} -p ${conn.port} -- ${target}`;
      return cmd;
    }
    if (route.mode === "gcp_iap") {
      const safeHost = shellQuote(conn.host) === conn.host ? "%h" : proxyQuote(conn.host);
      const proxy = `gcloud compute start-iap-tunnel ${safeHost} %p --listen-on-stdin --project ${proxyQuote(route.project)} --zone ${proxyQuote(route.zone)}`;
      cmd += `-o ${shellQuote(`ProxyCommand=${proxy}`)} -p ${conn.port} -- ${target}`;
      return cmd;
    }
    if (route.mode === "cloudflare") {
      const safeHost = shellQuote(conn.host) === conn.host ? "%h" : proxyQuote(conn.host);
      const proxy = `cloudflared access ssh --hostname ${safeHost}`;
      cmd += `-o ${shellQuote(`ProxyCommand=${proxy}`)} -p ${conn.port} -- ${target}`;
      return cmd;
    }
    if (route.mode === "azure_bastion") {
      const safeHost = shellQuote(conn.host) === conn.host ? "%h" : proxyQuote(conn.host);
      const proxy = `az network bastion tunnel --name ${proxyQuote(route.bastionName)} --resource-group ${proxyQuote(route.resourceGroup)} --target-resource-id ${safeHost} --resource-port ${conn.port}`;
      cmd += `-o ${shellQuote(`ProxyCommand=${proxy}`)} -p ${conn.port} -- ${target}`;
      return cmd;
    }

    const bastionUser = conn.bastion_user || conn.user;
    const bastion = splitBastion(conn.bastion);
    if (conn.use_kerberos) {
      // Interactive bastion: log into the bastion and hand it the target.
      // Its port is only pinned when the stored value has one.
      if (bastion.port) cmd += `-p ${bastion.port} `;
      cmd += `-- ${shellQuote(`${bastionUser}@${bastion.host}`)} ${target}`;
    } else {
      cmd += `-J ${shellQuote(`${bastionUser}@${conn.bastion}`)} -p ${conn.port} -- ${target}`;
    }
  } else {
    cmd += `-p ${conn.port} -- ${target}`;
  }

  return cmd;
}
