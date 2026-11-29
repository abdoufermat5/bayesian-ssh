<script lang="ts">
  import type { Snippet } from "svelte";
  import { Plus, X } from "lucide-svelte";

  interface Props {
    id: string;
    label: string;
    placeholder: string;
    inputValue: string;
    items: string[];
    removeLabelPrefix: string;
    hint?: Snippet;
    onAdd: () => void;
    onRemove: (item: string) => void;
  }

  let {
    id,
    label,
    placeholder,
    inputValue = $bindable(),
    items,
    removeLabelPrefix,
    hint,
    onAdd,
    onRemove,
  }: Props = $props();
</script>

<div class="field">
  <label for={id} class="field-label">{label}</label>
  <div class="flex gap-2">
    <input
      {id}
      type="text"
      class="input input-mono flex-1"
      {placeholder}
      autocomplete="off"
      spellcheck="false"
      bind:value={inputValue}
      onkeydown={(e) => {
        if (e.key === "Enter") {
          e.preventDefault();
          onAdd();
        }
      }}
    />
    <button type="button" class="btn btn-secondary" onclick={onAdd}>
      <Plus size={14} />
      Add
    </button>
  </div>
  {#if hint}
    <span class="field-hint">{@render hint()}</span>
  {/if}
  {#if items.length > 0}
    <div class="flex flex-wrap gap-1.5">
      {#each items as item (item)}
        <span class="tag gap-1 pr-0.5">
          {item}
          <button
            type="button"
            class="btn-icon btn-icon-sm text-muted hover:text-error"
            onclick={() => onRemove(item)}
            aria-label="{removeLabelPrefix} {item}"
          >
            <X size={11} />
          </button>
        </span>
      {/each}
    </div>
  {/if}
</div>
