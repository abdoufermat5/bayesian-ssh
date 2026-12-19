<script lang="ts">
  import ModalShell from "$lib/components/ui/ModalShell.svelte";
  import { pendingConfirm, settleConfirm } from "$lib/stores/confirm.svelte";

  const request = $derived(pendingConfirm());
</script>

{#if request}
  <ModalShell open={true} title={request.title} role="alertdialog" width="sm" onClose={() => settleConfirm(false)}>
    <div class="modal-header">
      <h2 class="modal-title">{request.title}</h2>
    </div>
    <div class="modal-body">
      <p class="type-body">{request.body}</p>
    </div>
    <div class="modal-footer">
      <button type="button" class="btn btn-secondary" onclick={() => settleConfirm(false)}>Cancel</button>
      <button type="button" class="btn btn-primary" data-autofocus onclick={() => settleConfirm(true)}>
        {request.confirmLabel}
      </button>
    </div>
  </ModalShell>
{/if}
