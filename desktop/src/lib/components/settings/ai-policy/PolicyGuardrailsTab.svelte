<script lang="ts">
  import { ChevronDown, ChevronRight, Shield } from "lucide-svelte";
  import PolicyChipField from "./PolicyChipField.svelte";
  import { addItem, removeItem, type DraftPolicy } from "./policyHelpers";

  interface Props {
    draft: DraftPolicy;
    readPathInput: string;
    writePathInput: string;
    denyPathInput: string;
    denyCmdInput: string;
    showBuiltins: boolean;
    builtInReadPaths: string[];
    builtInDenyPaths: string[];
    builtInDenyCmds: string[];
  }

  let {
    draft = $bindable(),
    readPathInput = $bindable(),
    writePathInput = $bindable(),
    denyPathInput = $bindable(),
    denyCmdInput = $bindable(),
    showBuiltins = $bindable(),
    builtInReadPaths,
    builtInDenyPaths,
    builtInDenyCmds,
  }: Props = $props();
</script>

<PolicyChipField
  id="ai-read-paths"
  label="Readable paths"
  placeholder="/var/log/**, /etc/nginx/**"
  bind:inputValue={readPathInput}
  items={draft.read_paths}
  removeLabelPrefix="Remove readable path"
  onAdd={() => {
    draft.read_paths = addItem(draft.read_paths, readPathInput);
    readPathInput = "";
  }}
  onRemove={(p) => (draft.read_paths = removeItem(draft.read_paths, p))}
>
  {#snippet hint()}
    Leave empty to inherit built-in defaults ({builtInReadPaths.join(", ") || "/var/log/**, /etc/**, /srv/**"}).
  {/snippet}
</PolicyChipField>

<PolicyChipField
  id="ai-write-paths"
  label="Writable paths"
  placeholder="/etc/nginx/**, /srv/app/**"
  bind:inputValue={writePathInput}
  items={draft.write_paths}
  removeLabelPrefix="Remove writable path"
  onAdd={() => {
    draft.write_paths = addItem(draft.write_paths, writePathInput);
    writePathInput = "";
  }}
  onRemove={(p) => (draft.write_paths = removeItem(draft.write_paths, p))}
>
  {#snippet hint()}
    When set, <code class="mono">edit_file</code> is denied outside these globs (and still requires approval inside them).
  {/snippet}
</PolicyChipField>

<PolicyChipField
  id="ai-deny-paths"
  label="Extra blocked paths"
  placeholder="/var/lib/secrets/**, **/*.p12"
  bind:inputValue={denyPathInput}
  items={draft.deny_paths}
  removeLabelPrefix="Remove blocked path"
  onAdd={() => {
    draft.deny_paths = addItem(draft.deny_paths, denyPathInput);
    denyPathInput = "";
  }}
  onRemove={(p) => (draft.deny_paths = removeItem(draft.deny_paths, p))}
>
  {#snippet hint()}
    Added on top of the built-in protected paths (never drops built-ins).
  {/snippet}
</PolicyChipField>

<PolicyChipField
  id="ai-deny-cmds"
  label="Extra blocked commands"
  placeholder="kubectl delete *, DROP TABLE *"
  bind:inputValue={denyCmdInput}
  items={draft.deny}
  removeLabelPrefix="Remove blocked command"
  onAdd={() => {
    draft.deny = addItem(draft.deny, denyCmdInput);
    denyCmdInput = "";
  }}
  onRemove={(cmd) => (draft.deny = removeItem(draft.deny, cmd))}
>
  {#snippet hint()}
    Matched on the parsed command AST, added on top of built-in blocked commands.
  {/snippet}
</PolicyChipField>

{#if builtInDenyPaths.length > 0 || builtInDenyCmds.length > 0}
  <div class="rounded-lg border border-border bg-panel">
    <button
      type="button"
      class="flex h-9 w-full cursor-pointer items-center gap-2 px-3 text-left text-xs font-medium text-secondary hover:text-primary"
      aria-expanded={showBuiltins}
      onclick={() => (showBuiltins = !showBuiltins)}
    >
      {#if showBuiltins}<ChevronDown size={14} />{:else}<ChevronRight size={14} />{/if}
      <Shield size={13} class="text-accent" />
      Always-enforced built-in guardrails ({builtInDenyPaths.length} paths · {builtInDenyCmds.length} commands)
    </button>
    {#if showBuiltins}
      <div class="flex flex-col gap-3 border-t border-border-subtle p-3">
        <div>
          <div class="eyebrow mb-1.5">Built-in protected paths</div>
          <div class="flex flex-wrap gap-1">
            {#each builtInDenyPaths as p (p)}
              <span class="tag">{p}</span>
            {/each}
          </div>
        </div>
        <div>
          <div class="eyebrow mb-1.5">Built-in blocked commands</div>
          <div class="flex flex-wrap gap-1">
            {#each builtInDenyCmds as c (c)}
              <span class="tag">{c}</span>
            {/each}
          </div>
        </div>
      </div>
    {/if}
  </div>
{/if}
