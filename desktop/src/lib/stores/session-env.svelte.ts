/** Active profile name mirrored for session/tunnel stamps without importing appState. */

let activeEnv = $state("default");
const sessionEnvs = new Map<string, string>();

export function setSessionActiveEnv(env: string): void {
  activeEnv = env.trim() || "default";
}

export function getSessionActiveEnv(): string {
  return activeEnv;
}

export function rememberSessionEnv(sessionId: string, env = activeEnv): void {
  if (!sessionId) return;
  sessionEnvs.set(sessionId, env);
}

export function sessionOpenedEnv(sessionId: string): string | undefined {
  return sessionEnvs.get(sessionId);
}

export function forgetSessionEnv(sessionId: string): void {
  sessionEnvs.delete(sessionId);
}

/** True when `openedEnv` belongs to a profile other than the one now active. */
export function isLeftoverEnv(openedEnv: string | undefined | null): boolean {
  return Boolean(openedEnv && openedEnv !== activeEnv);
}

export function leftoverEnvMessage(openedEnv: string, action: string): string {
  return `This ${action} belongs to profile '${openedEnv}'. Switch back to that profile to continue.`;
}
