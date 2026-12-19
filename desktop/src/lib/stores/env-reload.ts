import { reloadAi, requestAiSettingsReload } from "$lib/stores/ai.svelte";
import { loadSnippets, resetSnippetsForEnvSwitch } from "$lib/stores/snippets.svelte";
import { refreshTunnels } from "$lib/stores/tunnels.svelte";
import { resetTerminalInventoryForEnvSwitch } from "$lib/stores/terminal.svelte";

/** Reload long-lived UI state that is scoped to the active profile. */
export async function reloadEnvScopedStores(): Promise<void> {
  resetSnippetsForEnvSwitch();
  resetTerminalInventoryForEnvSwitch();
  requestAiSettingsReload();
  // Dynamic imports: these modules read `appState`, which loads this file.
  const workspaces = import("$lib/stores/workspaces.svelte");
  const filesHost = import("$lib/stores/filesHost.svelte");
  void filesHost.then((m) => m.takeFilesRequest());
  await Promise.all([
    loadSnippets(true).catch(() => []),
    refreshTunnels(),
    workspaces.then((m) => m.loadWorkspaces(true)),
    reloadAi(),
  ]);
}
