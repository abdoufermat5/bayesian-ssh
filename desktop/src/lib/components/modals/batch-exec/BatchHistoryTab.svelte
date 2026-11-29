<script lang="ts">
  import { Trash2 } from "lucide-svelte";
  import type { BatchRunRecord } from "./batchTypes";

  interface Props {
    history: BatchRunRecord[];
    onClearHistory: () => void;
    onInspect: (item: BatchRunRecord) => void;
    onRunAgain: (item: BatchRunRecord) => void;
  }

  let { history, onClearHistory, onInspect, onRunAgain }: Props = $props();
</script>

<div class="flex min-h-0 flex-1 flex-col gap-3 overflow-hidden p-5">
  <div class="flex items-center justify-between">
    <span class="text-xs text-muted">Last {history.length} batch run{history.length === 1 ? "" : "s"} in this workspace</span>
    {#if history.length > 0}
      <button type="button" class="btn btn-danger-ghost btn-sm" onclick={onClearHistory}>
        <Trash2 size={14} />
        Clear history
      </button>
    {/if}
  </div>

  {#if history.length > 0}
    <div class="table-wrap min-h-0 overflow-y-auto">
      <table class="data-table">
        <thead>
          <tr>
            <th>Command</th>
            <th class="w-24">Mode</th>
            <th class="w-28">Hosts</th>
            <th class="w-20">Duration</th>
            <th class="w-44">When</th>
            <th class="w-40"><span class="sr-only">Actions</span></th>
          </tr>
        </thead>
        <tbody>
          {#each history as item (item.id)}
            {@const passed = item.results?.filter((r) => r.success).length ?? 0}
            <tr>
              <td class="max-w-0"><span class="block truncate font-mono text-xs text-primary">{item.command}</span></td>
              <td><span class="badge {item.dryRun ? 'badge-neutral' : 'badge-accent'}">{item.dryRun ? "Dry run" : "Live"}</span></td>
              <td class="tabular-nums">
                <span class={passed < item.targetCount ? "text-error" : ""}>{passed}/{item.targetCount}</span> passed
              </td>
              <td class="font-mono text-xs tabular-nums">{item.durationMs} ms</td>
              <td class="text-xs">{new Date(item.timestamp).toLocaleString()}</td>
              <td>
                <div class="row-actions">
                  <button
                    type="button"
                    class="btn btn-ghost btn-sm"
                    onclick={() => onInspect(item)}
                  >
                    Inspect
                  </button>
                  <button
                    type="button"
                    class="btn btn-secondary btn-sm"
                    onclick={() => onRunAgain(item)}
                  >
                    Run again
                  </button>
                </div>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {:else}
    <div class="empty-state">
      <div class="empty-state-title">No batch runs yet</div>
      <div class="empty-state-desc">Runs and dry runs appear here so you can inspect or repeat them.</div>
    </div>
  {/if}
</div>
