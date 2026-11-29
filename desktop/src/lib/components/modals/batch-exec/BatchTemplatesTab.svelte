<script lang="ts">
  import { Plus, Trash2 } from "lucide-svelte";
  import { BUILTIN_TEMPLATE_IDS, type CommandTemplate } from "./batchTypes";

  interface Props {
    templates: CommandTemplate[];
    newTemplateName: string;
    newTemplateCmd: string;
    onAddTemplate: () => void;
    onDeleteTemplate: (id: string) => void;
    onApplyTemplate: (cmd: string) => void;
  }

  let {
    templates,
    newTemplateName = $bindable(),
    newTemplateCmd = $bindable(),
    onAddTemplate,
    onDeleteTemplate,
    onApplyTemplate,
  }: Props = $props();
</script>

<div class="flex min-h-0 flex-1 flex-col gap-3 overflow-hidden p-5">
  <form
    class="flex shrink-0 items-end gap-2"
    onsubmit={(e) => {
      e.preventDefault();
      onAddTemplate();
    }}
  >
    <div class="field w-52">
      <label class="field-label" for="tmpl-name">Name</label>
      <input id="tmpl-name" class="input" bind:value={newTemplateName} placeholder="Health check" />
    </div>
    <div class="field flex-1">
      <label class="field-label" for="tmpl-cmd">Command</label>
      <input
        id="tmpl-cmd"
        class="input input-mono"
        bind:value={newTemplateCmd}
        placeholder="curl -sI https://localhost"
        spellcheck="false"
      />
    </div>
    <button type="submit" class="btn btn-secondary" disabled={!newTemplateName.trim() || !newTemplateCmd.trim()}>
      <Plus size={14} />
      Add template
    </button>
  </form>

  <div class="table-wrap min-h-0 overflow-y-auto">
    <table class="data-table">
      <thead>
        <tr>
          <th class="w-48">Name</th>
          <th>Command</th>
          <th class="w-24">Type</th>
          <th class="w-36"><span class="sr-only">Actions</span></th>
        </tr>
      </thead>
      <tbody>
        {#each templates as tmpl (tmpl.id)}
          {@const builtin = BUILTIN_TEMPLATE_IDS.has(tmpl.id)}
          <tr>
            <td class="text-primary">{tmpl.name}</td>
            <td class="max-w-0"><span class="block truncate font-mono text-xs" title={tmpl.command}>{tmpl.command}</span></td>
            <td><span class="badge badge-neutral">{builtin ? "Built-in" : "Custom"}</span></td>
            <td>
              <div class="row-actions">
                {#if !builtin}
                  <button
                    type="button"
                    class="btn-icon btn-icon-danger"
                    aria-label="Delete template {tmpl.name}"
                    onclick={() => onDeleteTemplate(tmpl.id)}
                  >
                    <Trash2 size={14} />
                  </button>
                {/if}
                <button type="button" class="btn btn-secondary btn-sm" onclick={() => onApplyTemplate(tmpl.command)}>
                  Use
                </button>
              </div>
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
</div>
