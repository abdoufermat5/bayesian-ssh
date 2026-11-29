<script lang="ts">
  import type { Connection, Prediction } from "$lib/types";
  import { predictionDetail, predictionReason } from "$lib/utils/prediction";

  interface Props {
    suggestions: Prediction[];
    now: number;
    disabled: boolean;
    compact?: boolean;
    onConnect: (conn: Connection) => void;
  }

  let { suggestions, now, disabled, compact = false, onConnect }: Props = $props();
</script>

<div class="suggested-row" class:is-compact={compact} role="region" aria-label="Suggested connections">
  <span class="suggested-mark" aria-hidden="true">Suggested ›</span>
  {#each suggestions as item (item.connection.id)}
    <button
      type="button"
      class="suggested-link"
      onclick={() => onConnect(item.connection)}
      {disabled}
      title={`Connect · ${predictionDetail(item)}`}
    >
      <span>{item.connection.name}</span>
      <span class="text-muted">· {predictionReason(item, now)}</span>
    </button>
  {/each}
</div>

<style>
  /* Suggested connections: one quiet mono line under the toolbar. */
  .suggested-row {
    display: flex;
    flex-shrink: 0;
    flex-wrap: wrap;
    align-items: center;
    column-gap: 1rem;
    row-gap: 4px;
    padding: 0 1.5rem 0.75rem;
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    line-height: var(--text-xs--line-height);
    color: var(--color-secondary);
  }
  .suggested-row.is-compact {
    padding-bottom: 0.5rem;
  }
  .suggested-mark {
    user-select: none;
    font-size: var(--text-2xs);
    line-height: var(--text-2xs--line-height);
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--color-muted);
  }
  .suggested-link {
    display: inline-flex;
    align-items: center;
    min-height: 24px;
    gap: 6px;
    font-size: var(--text-xs);
    line-height: var(--text-xs--line-height);
    color: var(--color-primary);
    transition: color var(--transition-duration-fast) var(--ease-out);
  }
  .suggested-link:hover:not(:disabled) {
    color: var(--color-accent);
  }
  .suggested-link:disabled {
    color: var(--color-disabled-fg);
    cursor: not-allowed;
  }
  .suggested-link:disabled span {
    color: var(--color-disabled-fg);
  }
</style>
