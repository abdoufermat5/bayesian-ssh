<script lang="ts">
  import { X, FolderOpen, ChevronRight } from "lucide-svelte";
  import ModalShell from "$lib/components/ui/ModalShell.svelte";
  import CustomSelect from "$lib/components/ui/CustomSelect.svelte";
  import {
    CLOUD_ROUTE_OPTIONS,
    describeCloudRoute,
    parseCloudRoute,
    serializeCloudRoute,
    type CloudRoute,
    type CloudRouteMode,
  } from "$lib/utils/cloud-route";

  interface Props {
    isEditing: boolean;
    modalName: string;
    modalHost: string;
    modalUser: string;
    modalPort: number;
    modalUseKerberos: boolean;
    modalForwardAgent: boolean;
    modalBastion: string;
    modalBastionUser: string;
    modalKeyPath: string;
    modalTagsString: string;
    onClose: () => void;
    onSave: () => void;
    onBrowseKey: () => void;
  }

  let {
    isEditing,
    modalName = $bindable(),
    modalHost = $bindable(),
    modalUser = $bindable(),
    modalPort = $bindable(),
    modalUseKerberos = $bindable(),
    modalForwardAgent = $bindable(),
    modalBastion = $bindable(),
    modalBastionUser = $bindable(),
    modalKeyPath = $bindable(),
    modalTagsString = $bindable(),
    onClose,
    onSave,
    onBrowseKey,
  }: Props = $props();

  const title = $derived(isEditing ? "Edit host" : "New host");

  // Capture initial route once on mount; ConnectionModal is freshly mounted each time it opens.
  // svelte-ignore state_referenced_locally
  const initialRoute = parseCloudRoute(modalBastion);
  let routeMode = $state<CloudRouteMode>(initialRoute.mode);
  let jumpHost = $state(initialRoute.mode === "jump" ? initialRoute.host : "");
  let ssmRegion = $state(initialRoute.mode === "aws_ssm" ? initialRoute.region : "");
  let ssmProfile = $state(initialRoute.mode === "aws_ssm" ? initialRoute.profile : "");
  let iapProject = $state(initialRoute.mode === "gcp_iap" ? initialRoute.project : "");
  let iapZone = $state(initialRoute.mode === "gcp_iap" ? initialRoute.zone : "");
  let azureResourceGroup = $state(initialRoute.mode === "azure_bastion" ? initialRoute.resourceGroup : "");
  let azureBastionName = $state(initialRoute.mode === "azure_bastion" ? initialRoute.bastionName : "");

  // Connection options starts open when any route or auth/agent option is already set.
  // svelte-ignore state_referenced_locally
  let showOptions = $state(
    Boolean(modalBastion?.trim() || modalBastionUser?.trim() || modalUseKerberos || modalForwardAgent),
  );

  const currentRoute = $derived.by<CloudRoute>(() => {
    switch (routeMode) {
      case "direct":
        return { mode: "direct" };
      case "jump":
        return { mode: "jump", host: jumpHost };
      case "aws_ssm":
        return { mode: "aws_ssm", region: ssmRegion, profile: ssmProfile };
      case "gcp_iap":
        return { mode: "gcp_iap", project: iapProject, zone: iapZone };
      case "cloudflare":
        return { mode: "cloudflare" };
      case "azure_bastion":
        return {
          mode: "azure_bastion",
          resourceGroup: azureResourceGroup,
          bastionName: azureBastionName,
        };
    }
  });

  const serializedBastion = $derived(serializeCloudRoute(currentRoute) ?? "");

  $effect(() => {
    modalBastion = serializedBastion;
    if (routeMode !== "jump" && modalBastionUser) {
      modalBastionUser = "";
    }
  });

  const hostPlaceholder = $derived.by(() => {
    switch (routeMode) {
      case "aws_ssm":
        return "i-0123456789abcdef0";
      case "gcp_iap":
        return "web-1";
      case "cloudflare":
        return "ssh.example.com";
      case "azure_bastion":
        return "/subscriptions/.../virtualMachines/vm-1";
      default:
        return "10.0.0.12 or api.example.com";
    }
  });

  const optionsSummary = $derived.by(() => {
    const parts: string[] = [];
    const routeLabel = describeCloudRoute(currentRoute);
    if (routeLabel) parts.push(routeLabel);
    if (modalUseKerberos) parts.push("Kerberos");
    if (modalForwardAgent) parts.push("Agent fwd");
    return parts.join(" · ");
  });

  // Validation errors appear only after the first submit attempt, then live.
  let attempted = $state(false);
  const nameError = $derived(attempted && !modalName.trim() ? "Name is required" : null);
  const hostError = $derived(attempted && !modalHost.trim() ? "Host is required" : null);
  const jumpHostError = $derived(
    attempted && routeMode === "jump" && !jumpHost.trim() ? "Jump host is required" : null,
  );
  const iapProjectError = $derived(
    attempted && routeMode === "gcp_iap" && !iapProject.trim() ? "GCP project is required" : null,
  );
  const iapZoneError = $derived(
    attempted && routeMode === "gcp_iap" && !iapZone.trim() ? "GCP zone is required" : null,
  );
  const azureRgError = $derived(
    attempted && routeMode === "azure_bastion" && !azureResourceGroup.trim()
      ? "Resource group is required"
      : null,
  );
  const azureBastionError = $derived(
    attempted && routeMode === "azure_bastion" && !azureBastionName.trim()
      ? "Bastion name is required"
      : null,
  );

  const parsedTags = $derived(
    modalTagsString
      ? modalTagsString
          .split(",")
          .map((t) => t.trim())
          .filter(Boolean)
      : [],
  );

  function removeTag(tagToRemove: string) {
    modalTagsString = parsedTags.filter((t) => t !== tagToRemove).join(", ");
  }

  function handleRouteModeChange(next: string) {
    routeMode = next as CloudRouteMode;
    if (routeMode !== "jump") {
      modalBastionUser = "";
    }
  }

  function handleSubmit(e: SubmitEvent) {
    e.preventDefault();
    attempted = true;
    if (!modalName.trim()) {
      document.getElementById("c-name")?.focus();
      return;
    }
    if (!modalHost.trim()) {
      document.getElementById("c-host")?.focus();
      return;
    }
    if (routeMode === "jump" && !jumpHost.trim()) {
      showOptions = true;
      requestAnimationFrame(() => document.getElementById("c-bastion")?.focus());
      return;
    }
    if (routeMode === "gcp_iap" && (!iapProject.trim() || !iapZone.trim())) {
      showOptions = true;
      const focusId = !iapProject.trim() ? "c-iap-project" : "c-iap-zone";
      requestAnimationFrame(() => document.getElementById(focusId)?.focus());
      return;
    }
    if (routeMode === "azure_bastion" && (!azureResourceGroup.trim() || !azureBastionName.trim())) {
      showOptions = true;
      const focusId = !azureResourceGroup.trim() ? "c-az-rg" : "c-az-bastion";
      requestAnimationFrame(() => document.getElementById(focusId)?.focus());
      return;
    }

    modalBastion = serializedBastion;
    if (routeMode !== "jump") {
      modalBastionUser = "";
    }
    onSave();
  }
</script>

<ModalShell open={true} {title} {onClose} width="form">
  <form class="flex min-h-0 flex-1 flex-col" novalidate onsubmit={handleSubmit}>
    <div class="modal-header">
      <div class="min-w-0">
        <h2 class="modal-title">{title}</h2>
        <p class="modal-subtitle">
          {isEditing ? "Changes apply to new sessions." : "Saved to the active profile."}
        </p>
      </div>
      <button type="button" class="modal-close" onclick={onClose} aria-label="Close">
        <X size={16} />
      </button>
    </div>

    <div class="modal-body flex flex-col gap-4">
      <div class="field">
        <label for="c-name" class="field-label">Name</label>
        <input
          id="c-name"
          type="text"
          placeholder="prod-api-1"
          autocomplete="off"
          spellcheck="false"
          bind:value={modalName}
          class="input"
          class:input-invalid={nameError}
          aria-invalid={nameError ? "true" : undefined}
          aria-describedby={nameError ? "c-name-error" : undefined}
          data-autofocus
        />
        {#if nameError}
          <span id="c-name-error" class="field-error">{nameError}</span>
        {/if}
      </div>

      <div class="grid grid-cols-[1fr_96px] gap-3">
        <div class="field">
          <label for="c-host" class="field-label">Host</label>
          <input
            id="c-host"
            type="text"
            placeholder={hostPlaceholder}
            autocomplete="off"
            spellcheck="false"
            bind:value={modalHost}
            class="input input-mono"
            class:input-invalid={hostError}
            aria-invalid={hostError ? "true" : undefined}
            aria-describedby={hostError ? "c-host-error" : undefined}
          />
          {#if hostError}
            <span id="c-host-error" class="field-error">{hostError}</span>
          {/if}
        </div>
        <div class="field">
          <label for="c-port" class="field-label">Port</label>
          <input
            id="c-port"
            type="number"
            min="1"
            max="65535"
            placeholder="22"
            bind:value={modalPort}
            class="input input-mono tabular-nums"
          />
        </div>
      </div>

      <div class="field">
        <label for="c-user" class="field-label">User</label>
        <input
          id="c-user"
          type="text"
          placeholder="Default user"
          autocomplete="off"
          spellcheck="false"
          bind:value={modalUser}
          class="input input-mono"
        />
      </div>

      <div class="field">
        <label for="c-key" class="field-label">Identity file</label>
        <div class="flex gap-2">
          <input
            id="c-key"
            type="text"
            placeholder="~/.ssh/id_ed25519"
            autocomplete="off"
            spellcheck="false"
            bind:value={modalKeyPath}
            class="input input-mono flex-1"
          />
          <button type="button" class="btn btn-secondary" onclick={onBrowseKey}>
            <FolderOpen size={14} />
            Browse
          </button>
        </div>
        <span class="field-hint">Leave empty to use the SSH agent or your default keys.</span>
      </div>

      <div class="field">
        <label for="c-tags" class="field-label">Tags</label>
        <input
          id="c-tags"
          type="text"
          placeholder="prod, aws, backend"
          autocomplete="off"
          spellcheck="false"
          bind:value={modalTagsString}
          class="input"
        />
        {#if parsedTags.length > 0}
          <div class="flex flex-wrap gap-1.5">
            {#each parsedTags as tag (tag)}
              <span class="tag gap-0.5 py-0 pr-0">
                <span class="py-0.5">{tag}</span>
                <button
                  type="button"
                  class="inline-flex size-6 cursor-pointer items-center justify-center rounded-xs text-muted transition-colors hover:text-error"
                  onclick={() => removeTag(tag)}
                  aria-label={`Remove tag ${tag}`}
                >
                  <X size={12} />
                </button>
              </span>
            {/each}
          </div>
        {:else}
          <span class="field-hint">Separate tags with commas.</span>
        {/if}
      </div>

      <div class="rounded-md border border-border">
        <button
          type="button"
          class="flex h-9 w-full cursor-pointer items-center gap-1.5 rounded-md px-3 text-left text-sm text-secondary transition-colors hover:text-primary"
          aria-expanded={showOptions}
          aria-controls="c-options"
          onclick={() => (showOptions = !showOptions)}
        >
          <ChevronRight
            size={14}
            class="shrink-0 text-muted transition-transform duration-150 {showOptions ? 'rotate-90' : ''}"
          />
          <span class="shrink-0">Connection options</span>
          {#if !showOptions && optionsSummary}
            <span class="badge badge-neutral ml-auto max-w-[60%] truncate">{optionsSummary}</span>
          {/if}
        </button>
        {#if showOptions}
          <div id="c-options" class="flex flex-col gap-3 border-t border-border-subtle px-3 pb-3 pt-3">
            <div class="field">
              <label for="c-route-mode" class="field-label">Route / Bastion mode</label>
              <CustomSelect
                id="c-route-mode"
                ariaLabel="Route / Bastion mode"
                options={CLOUD_ROUTE_OPTIONS}
                value={routeMode}
                onChange={handleRouteModeChange}
              />
            </div>

            {#if routeMode === "jump"}
              <div class="grid grid-cols-[1fr_160px] gap-3">
                <div class="field">
                  <label for="c-bastion" class="field-label">Jump host</label>
                  <input
                    id="c-bastion"
                    type="text"
                    placeholder="bastion.example.com"
                    autocomplete="off"
                    spellcheck="false"
                    bind:value={jumpHost}
                    class="input input-mono"
                    class:input-invalid={jumpHostError}
                    aria-invalid={jumpHostError ? "true" : undefined}
                    aria-describedby={jumpHostError ? "c-bastion-error" : undefined}
                  />
                  {#if jumpHostError}
                    <span id="c-bastion-error" class="field-error">{jumpHostError}</span>
                  {/if}
                </div>
                <div class="field">
                  <label for="c-bastion-user" class="field-label">Jump user</label>
                  <input
                    id="c-bastion-user"
                    type="text"
                    placeholder="Same as user"
                    autocomplete="off"
                    spellcheck="false"
                    bind:value={modalBastionUser}
                    class="input input-mono"
                  />
                </div>
                <span class="field-hint col-span-2">Sessions connect to the jump host first, then to this host.</span>
              </div>
            {:else if routeMode === "aws_ssm"}
              <div class="grid grid-cols-2 gap-3">
                <div class="field">
                  <label for="c-ssm-region" class="field-label">AWS region</label>
                  <input
                    id="c-ssm-region"
                    type="text"
                    placeholder="eu-west-1 (optional)"
                    autocomplete="off"
                    spellcheck="false"
                    bind:value={ssmRegion}
                    class="input input-mono"
                  />
                </div>
                <div class="field">
                  <label for="c-ssm-profile" class="field-label">AWS profile</label>
                  <input
                    id="c-ssm-profile"
                    type="text"
                    placeholder="default (optional)"
                    autocomplete="off"
                    spellcheck="false"
                    bind:value={ssmProfile}
                    class="input input-mono"
                  />
                </div>
              </div>
              <span class="field-hint">
                Uses <code>aws ssm start-session</code> with the target EC2 instance ID in Host.
                Route URI: <code data-route-uri>{serializedBastion}</code>
              </span>
            {:else if routeMode === "gcp_iap"}
              <div class="grid grid-cols-2 gap-3">
                <div class="field">
                  <label for="c-iap-project" class="field-label">GCP project</label>
                  <input
                    id="c-iap-project"
                    type="text"
                    placeholder="my-gcp-project"
                    autocomplete="off"
                    spellcheck="false"
                    bind:value={iapProject}
                    class="input input-mono"
                    class:input-invalid={iapProjectError}
                    aria-invalid={iapProjectError ? "true" : undefined}
                    aria-describedby={iapProjectError ? "c-iap-project-error" : undefined}
                  />
                  {#if iapProjectError}
                    <span id="c-iap-project-error" class="field-error">{iapProjectError}</span>
                  {/if}
                </div>
                <div class="field">
                  <label for="c-iap-zone" class="field-label">GCP zone</label>
                  <input
                    id="c-iap-zone"
                    type="text"
                    placeholder="europe-west1-b"
                    autocomplete="off"
                    spellcheck="false"
                    bind:value={iapZone}
                    class="input input-mono"
                    class:input-invalid={iapZoneError}
                    aria-invalid={iapZoneError ? "true" : undefined}
                    aria-describedby={iapZoneError ? "c-iap-zone-error" : undefined}
                  />
                  {#if iapZoneError}
                    <span id="c-iap-zone-error" class="field-error">{iapZoneError}</span>
                  {/if}
                </div>
              </div>
              <span class="field-hint">
                Uses <code>gcloud compute start-iap-tunnel</code>.
                {#if serializedBastion}Route URI: <code data-route-uri>{serializedBastion}</code>{/if}
              </span>
            {:else if routeMode === "cloudflare"}
              <span class="field-hint">
                Connects via <code>cloudflared access ssh --hostname</code> using the Host field.
                Route URI: <code data-route-uri>{serializedBastion}</code>
              </span>
            {:else if routeMode === "azure_bastion"}
              <div class="grid grid-cols-2 gap-3">
                <div class="field">
                  <label for="c-az-rg" class="field-label">Resource group</label>
                  <input
                    id="c-az-rg"
                    type="text"
                    placeholder="rg-prod"
                    autocomplete="off"
                    spellcheck="false"
                    bind:value={azureResourceGroup}
                    class="input input-mono"
                    class:input-invalid={azureRgError}
                    aria-invalid={azureRgError ? "true" : undefined}
                    aria-describedby={azureRgError ? "c-az-rg-error" : undefined}
                  />
                  {#if azureRgError}
                    <span id="c-az-rg-error" class="field-error">{azureRgError}</span>
                  {/if}
                </div>
                <div class="field">
                  <label for="c-az-bastion" class="field-label">Bastion name</label>
                  <input
                    id="c-az-bastion"
                    type="text"
                    placeholder="bastion-eu"
                    autocomplete="off"
                    spellcheck="false"
                    bind:value={azureBastionName}
                    class="input input-mono"
                    class:input-invalid={azureBastionError}
                    aria-invalid={azureBastionError ? "true" : undefined}
                    aria-describedby={azureBastionError ? "c-az-bastion-error" : undefined}
                  />
                  {#if azureBastionError}
                    <span id="c-az-bastion-error" class="field-error">{azureBastionError}</span>
                  {/if}
                </div>
              </div>
              <span class="field-hint">
                Uses <code>az network bastion tunnel</code> with the VM resource ID in Host.
                {#if serializedBastion}Route URI: <code data-route-uri>{serializedBastion}</code>{/if}
              </span>
            {/if}

            <label
              for="c-krb"
              class="flex cursor-pointer items-center justify-between gap-4 rounded-md border border-border-subtle px-3 py-2.5"
            >
              <span class="flex min-w-0 flex-col gap-0.5">
                <span class="text-sm text-primary">Kerberos (GSSAPI)</span>
                <span class="text-xs text-muted">Authenticate with your Kerberos ticket.</span>
              </span>
              <input id="c-krb" type="checkbox" class="switch" bind:checked={modalUseKerberos} />
            </label>

            <label
              for="c-agent"
              class="flex cursor-pointer items-center justify-between gap-4 rounded-md border border-border-subtle px-3 py-2.5"
            >
              <span class="flex min-w-0 flex-col gap-0.5">
                <span class="text-sm text-primary">Forward SSH agent</span>
                <span class="text-xs text-muted">
                  Lets processes on the host use your local keys (ssh -A). Off unless you need it.
                </span>
              </span>
              <input id="c-agent" type="checkbox" class="switch" bind:checked={modalForwardAgent} />
            </label>
          </div>
        {/if}
      </div>
    </div>

    <div class="modal-footer">
      <button type="button" class="btn btn-secondary" onclick={onClose}>Cancel</button>
      <button type="submit" class="btn btn-primary">{isEditing ? "Save changes" : "Add host"}</button>
    </div>
  </form>
</ModalShell>
