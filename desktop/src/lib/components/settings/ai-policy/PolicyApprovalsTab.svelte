<script lang="ts">
  import CustomSelect from "$lib/components/ui/CustomSelect.svelte";
  import PolicyChipField from "./PolicyChipField.svelte";
  import { addItem, removeItem, TIER_OPTIONS, type DraftPolicy } from "./policyHelpers";

  interface Props {
    draft: DraftPolicy;
    inClientInput: string;
    twoPersonInput: string;
    twoPersonHostInput: string;
  }

  let {
    draft = $bindable(),
    inClientInput = $bindable(),
    twoPersonInput = $bindable(),
    twoPersonHostInput = $bindable(),
  }: Props = $props();
</script>

<div class="field">
  <label for="ai-approval-default" class="field-label">Default approval channel</label>
  <CustomSelect
    id="ai-approval-default"
    ariaLabel="Default approval channel"
    options={TIER_OPTIONS}
    bind:value={draft.approval.default}
  />
  <span class="field-hint">
    Used whenever a tool call requires confirmation and no tag or host override matches below.
  </span>
</div>

<PolicyChipField
  id="ai-approval-in-client"
  label="Approve in-client tags (T1)"
  placeholder="staging, dev"
  bind:inputValue={inClientInput}
  items={draft.approval.in_client}
  removeLabelPrefix="Remove in-client tag"
  onAdd={() => {
    draft.approval.in_client = addItem(draft.approval.in_client, inClientInput);
    inClientInput = "";
  }}
  onRemove={(tag) => (draft.approval.in_client = removeItem(draft.approval.in_client, tag))}
>
  {#snippet hint()}
    Low-risk, reversible changes on hosts with these trusted tags may be approved directly in the agent client.
  {/snippet}
</PolicyChipField>

<PolicyChipField
  id="ai-approval-two-person"
  label="Two-person approval tags (T3)"
  placeholder="prod, prod-db"
  bind:inputValue={twoPersonInput}
  items={draft.approval.two_person}
  removeLabelPrefix="Remove two-person tag"
  onAdd={() => {
    draft.approval.two_person = addItem(draft.approval.two_person, twoPersonInput);
    twoPersonInput = "";
  }}
  onRemove={(tag) => (draft.approval.two_person = removeItem(draft.approval.two_person, tag))}
>
  {#snippet hint()}
    Requires two separate approvals for hosts carrying any of these tags.
  {/snippet}
</PolicyChipField>

<PolicyChipField
  id="ai-approval-two-person-hosts"
  label="Two-person approval host globs"
  placeholder="db-*, prod-*"
  bind:inputValue={twoPersonHostInput}
  items={draft.approval.two_person_hosts}
  removeLabelPrefix="Remove two-person host pattern"
  onAdd={() => {
    draft.approval.two_person_hosts = addItem(draft.approval.two_person_hosts, twoPersonHostInput);
    twoPersonHostInput = "";
  }}
  onRemove={(h) => (draft.approval.two_person_hosts = removeItem(draft.approval.two_person_hosts, h))}
>
  {#snippet hint()}
    Connection-name patterns that always require two approvals, regardless of tags.
  {/snippet}
</PolicyChipField>
