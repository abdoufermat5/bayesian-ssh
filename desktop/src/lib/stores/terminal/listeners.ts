import { invoke, Channel } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { notify } from "$lib/stores/notifications.svelte";
import type { PtyChunk } from "$lib/utils/terminal-xterm";
import { setWindowProgress } from "$lib/utils/window-signals";
import { describeConnectFailure } from "$lib/utils/connect-failure";
import { createRuntime, disposeRuntime, flushRuntime, runtimes } from "$lib/stores/terminal-runtime";
import {
  initThemeSyncForTerminals,
  teardownThemeSyncForTerminals,
} from "$lib/stores/terminal-appearance.svelte";
import {
  cleanupTabUi,
  CONNECT_WINDOW_MS,
  failConnect,
  findDetachedSession,
  findTab,
  removeDetachedSession,
  removePopoutSession,
  SSH_ERROR_EXIT,
  syncActiveSessionCount,
  syncDetachedSessions,
  syncPopoutSessions,
  termStore,
  type HistoryCallback,
  type ReattachSessionPayload,
} from "./state.svelte";
import { getBroadcastTargetIds, stopBroadcast } from "./broadcast-blocks";
import { deliverPtyOutput, mountReattachedSession } from "./xterm-mount";

let listenersReady = false;
let listenersInFlight: Promise<void> | null = null;
let unlistenExit: UnlistenFn | null = null;
let unlistenExitStatus: UnlistenFn | null = null;
let unlistenSessionClosed: UnlistenFn | null = null;
let unlistenSessionDocked: UnlistenFn | null = null;
let unlistenHistoryUpdated: UnlistenFn | null = null;

/**
 * Called on `history-updated`, which the backend emits only after a session's
 * end has been written to the database. Reloading on `pty-exit` instead raced
 * that write and left closed sessions displayed as "Running".
 */
let onHistoryUpdated: HistoryCallback | null = null;

export async function initTerminalListeners(onHistoryChanged?: HistoryCallback) {
  if (listenersReady) return;
  if (listenersInFlight) {
    // Registration already in progress — wait for it to finish.
    await listenersInFlight;
    if (listenersReady) return;
  }

  onHistoryUpdated = onHistoryChanged ?? null;

  const registration = (async () => {
    try {
      initThemeSyncForTerminals();

      const [, , , exitStatusUn, exitUn, sessionClosedUn, sessionDockedUn, historyUpdatedUn] =
        await Promise.all([
          syncDetachedSessions(),
          syncPopoutSessions(),
          syncActiveSessionCount(),
          listen("pty-exit-status", (event) => {
            const payload = event.payload as { session_id: string; exit_code: number };
            termStore.exitCodes.set(payload.session_id, payload.exit_code);
          }),
          listen("pty-exit", (event) => {
            const sessionId = event.payload as string;
            const exitCode = termStore.exitCodes.get(sessionId);
            termStore.exitCodes.delete(sessionId);

            if (findDetachedSession(sessionId)) {
              termStore.awayGroups.delete(sessionId);
              removeDetachedSession(sessionId);
              return;
            }

            if (termStore.popoutSessions.some((s) => s.id === sessionId)) {
              termStore.awayGroups.delete(sessionId);
              removePopoutSession(sessionId);
              return;
            }

            const tab = findTab(sessionId);
            const rt = runtimes.get(sessionId);
            if (
              termStore.broadcastMode !== "off" &&
              tab &&
              getBroadcastTargetIds().includes(sessionId)
            ) {
              stopBroadcast(`Broadcast paused: ${tab.name} disconnected`);
            }
            if (
              tab &&
              exitCode === SSH_ERROR_EXIT &&
              tab.status !== "exited" &&
              Date.now() - tab.connectStartedAt < CONNECT_WINDOW_MS
            ) {
              // ssh gave up while connecting: keep the tab and explain, don't close it.
              if (rt) {
                flushRuntime(rt);
              }
              failConnect(tab, describeConnectFailure(rt?.recentOutput ?? ""));
              void syncActiveSessionCount();
              return;
            }
            const unexpectedDrop = Boolean(tab?.conn && exitCode !== undefined && exitCode !== 0);
            if (tab) {
              tab.status = "exited";
              tab.progress = null;
              tab.disconnectedUnexpectedly = unexpectedDrop;
              if (tab.id === termStore.activeTabId) {
                void setWindowProgress(0, 0);
              }
            }
            if (rt) {
              // Flush pending output first so the disconnect notice lands after it.
              flushRuntime(rt);
              termStore.xtermMod?.safeWrite(rt.term, "\n\x1b[1;33mSession disconnected.\x1b[0m\r\n");
            }

            if (unexpectedDrop) {
              // Keep the pane open with a Bastion/Kerberos-safe Reconnect bar.
              void syncActiveSessionCount();
              return;
            }

            setTimeout(() => {
              cleanupTabUi(sessionId);
            }, 800);
          }),
          listen("session-closed", async () => {
            await Promise.all([
              syncDetachedSessions(),
              syncPopoutSessions(),
              syncActiveSessionCount(),
            ]);
          }),
          listen("session-docked", async (event) => {
            const payload = event.payload as {
              session_id?: string;
              sessionId?: string;
              connection_name?: string;
              connectionName?: string;
            };
            const sessionId = payload.session_id ?? payload.sessionId;
            if (!sessionId) return;
            const connectionName = payload.connection_name ?? payload.connectionName ?? "Terminal";
            removePopoutSession(sessionId);
            createRuntime(sessionId);
            try {
              const outputChannel = new Channel<PtyChunk>((chunk) => {
                deliverPtyOutput(sessionId, chunk.data, chunk.bytes);
              });
              const info = await invoke<ReattachSessionPayload>("attach_pty_output", {
                sessionId,
                output: outputChannel,
              });
              await mountReattachedSession(info);
              notify(`"${info.connection_name || connectionName}" docked — output restored`, "success");
            } catch (e: unknown) {
              disposeRuntime(sessionId);
              notify(`Failed to dock "${connectionName}": ${String(e)}`, "error");
            }
            await syncActiveSessionCount();
          }),
          listen("history-updated", () => {
            void onHistoryUpdated?.();
          }),
        ]);

      unlistenExitStatus = exitStatusUn;
      unlistenExit = exitUn;
      unlistenSessionClosed = sessionClosedUn;
      unlistenSessionDocked = sessionDockedUn;
      unlistenHistoryUpdated = historyUpdatedUn;

      listenersReady = true;
    } catch (err) {
      unlistenExit?.();
      unlistenExitStatus?.();
      unlistenSessionClosed?.();
      unlistenSessionDocked?.();
      unlistenHistoryUpdated?.();
      unlistenExit = null;
      unlistenExitStatus = null;
      unlistenSessionClosed = null;
      unlistenSessionDocked = null;
      unlistenHistoryUpdated = null;
      listenersReady = false;
      throw err;
    } finally {
      listenersInFlight = null;
    }
  })();

  listenersInFlight = registration;
  await registration;
}

export async function teardownTerminalListeners() {
  // Wait for an in-flight registration to settle before tearing down, so
  // listeners registered after the teardown can't leak.
  if (listenersInFlight) {
    await listenersInFlight.catch(() => {});
  }
  teardownThemeSyncForTerminals();
  unlistenExit?.();
  unlistenExitStatus?.();
  unlistenSessionClosed?.();
  unlistenSessionDocked?.();
  unlistenHistoryUpdated?.();
  unlistenExit = null;
  unlistenExitStatus = null;
  unlistenSessionClosed = null;
  unlistenSessionDocked = null;
  unlistenHistoryUpdated = null;
  listenersReady = false;
  listenersInFlight = null;
}
