/** Map credential and askpass failures to a next step the user can take. */
export function clarifyCredentialError(raw: unknown): string {
  const message = String(raw);
  const lower = message.toLowerCase();
  if (lower.includes("credential vault is locked") || (lower.includes("vault") && lower.includes("locked"))) {
    return `${message} Unlock the vault in Settings → Connection, or run \`bssh credentials unlock\`.`;
  }
  if (lower.includes("no stored password")) {
    return `${message} Store one in Settings → Connection, or run \`bssh credentials set <host>\`.`;
  }
  if (
    lower.includes("was rejected by the server") ||
    (lower.includes("stored password") && lower.includes("rejected"))
  ) {
    return `${message} Update the saved password in Settings → Connection, or run \`bssh credentials set <host>\`.`;
  }
  if (lower.includes("could not find the bssh cli executable") || lower.includes("askpass")) {
    return `${message} Install the bssh CLI next to the desktop app, or set BSSH_ASKPASS_BIN.`;
  }
  return message;
}
