<script lang="ts">
  import { onMount } from "svelte";
  import { Eye, Plus, RefreshCw, Trash2, X } from "lucide-svelte";
  import { invoke } from "@tauri-apps/api/core";
  import type { Source, SourceKind, SyncReport } from "$lib/types";
  import CustomSelect from "$lib/components/ui/CustomSelect.svelte";
  import { sourceKindMeta } from "$lib/components/hosts/SourceBadge.svelte";
  import { notify } from "$lib/stores/notifications.svelte";
  import { formatRelative } from "$lib/utils/timezone";

  let sources = $state<Source[]>([]);
  let loading = $state(true);
  let busy = $state<string | null>(null);
  let reports = $state<Record<string, SyncReport>>({});
  let showAdd = $state(false);
  let removeTarget = $state<Source | null>(null);
  let deleteHosts = $state(false);

  let name = $state("");
  let kind = $state<SourceKind>("ssh-config");
  let path = $state("");
  let inventory = $state("");
  let profile = $state("");
  let regions = $state("");
  let address = $state("");
  let project = $state("");
  let user = $state("");
  let bastion = $state("");
  let includeOffline = $state(false);

  const kindOptions = [
    { value: "ssh-config", label: "SSH config", description: "Hosts from an OpenSSH config file" },
    { value: "ansible", label: "Ansible", description: "Ansible inventory" },
    { value: "tailscale", label: "Tailscale", description: "Devices in your tailnet" },
    { value: "aws", label: "AWS EC2", description: "Running instances" },
    { value: "gcp", label: "Google Cloud", description: "Running Compute Engine instances" },
    { value: "terraform", label: "Terraform", description: "State file or terraform show -json" },
    { value: "kubernetes", label: "Kubernetes", description: "Cluster nodes via kubectl" },
    { value: "azure", label: "Azure VMs", description: "Running Azure virtual machines" },
    { value: "hetzner", label: "Hetzner Cloud", description: "Servers via hcloud CLI" },
    { value: "digitalocean", label: "DigitalOcean", description: "Droplets via doctl CLI" },
  ];

  const awsAddressOptions = [
    { value: "private", label: "Private IP", description: "Default" },
    { value: "public", label: "Public IP" },
    { value: "dns", label: "Public DNS name" },
  ];
  const gcpAddressOptions = [
    { value: "internal", label: "Internal IP", description: "Default" },
    { value: "external", label: "External IP" },
  ];
  const privateDefaultAddressOptions = [
    { value: "private", label: "Private IP", description: "Default" },
    { value: "public", label: "Public IP" },
  ];
  const publicDefaultAddressOptions = [
    { value: "public", label: "Public IP", description: "Default" },
    { value: "private", label: "Private IP" },
  ];

  const supportsCloudConnectionDefaults = (k: SourceKind) =>
    k === "aws" ||
    k === "gcp" ||
    k === "terraform" ||
    k === "kubernetes" ||
    k === "azure" ||
    k === "hetzner" ||
    k === "digitalocean";

  const kindLabel = (k: SourceKind) => sourceKindMeta(k).label;
  const kindBadgeClass = (k: SourceKind) => sourceKindMeta(k).badgeClass;
  const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;

  const parsedRegions = $derived(
    regions
      .split(",")
      .map((region) => region.trim())
      .filter(Boolean),
  );

  // Required fields per kind, so "Add source" can't create a source that
  // fails on its first sync.
  const canAdd = $derived(
    name.trim() !== "" &&
      (kind !== "ansible" || inventory.trim() !== "") &&
      (kind !== "aws" || parsedRegions.length > 0) &&
      (kind !== "gcp" || project.trim() !== ""),
  );

  function reportChips(report: SyncReport): Array<{ label: string; cls: string }> {
    const chips = [
      { n: report.added, label: `${report.added} new`, cls: "badge-success" },
      { n: report.updated, label: `${report.updated} updated`, cls: "badge-neutral" },
      { n: report.unstaled, label: `${report.unstaled} back`, cls: "badge-success" },
      { n: report.stale, label: `${report.stale} missing → stale`, cls: "badge-warning" },
      { n: report.pruned, label: `${report.pruned} pruned`, cls: "badge-error" },
      { n: report.skipped_invalid, label: `${report.skipped_invalid} skipped (invalid)`, cls: "badge-neutral" },
    ];
    return chips.filter((c) => c.n > 0);
  }

  onMount(load);

  async function load() {
    loading = true;
    try {
      sources = (await invoke<Source[] | null>("list_sources")) ?? [];
    } catch (error) {
      notify(`Failed to list sources: ${error}`, "error");
    } finally {
      loading = false;
    }
  }

  function resetForm() {
    name = "";
    kind = "ssh-config";
    path = "";
    inventory = "";
    profile = "";
    regions = "";
    address = "";
    project = "";
    user = "";
    bastion = "";
    includeOffline = false;
  }

  function handleKindChange(value: string) {
    kind = value as SourceKind;
    // Address enums differ per provider (e.g. private/public/dns vs internal/external).
    address = "";
  }

  async function addSource() {
    const config: Record<string, unknown> = {};
    if (kind === "ssh-config" && path.trim()) config.path = path.trim();
    if (kind === "ansible" && inventory.trim()) config.inventory = inventory.trim();
    if (kind === "tailscale" && includeOffline) config.include_offline = true;
    if (kind === "aws") {
      config.regions = parsedRegions;
      if (profile.trim()) config.profile = profile.trim();
      if (address) config.address = address;
    }
    if (kind === "gcp") {
      config.project = project.trim();
      if (address) config.address = address;
    }
    if (kind === "terraform") {
      if (path.trim()) config.path = path.trim();
      if (address) config.address = address;
    }
    if (kind === "kubernetes") {
      if (profile.trim()) config.profile = profile.trim();
      if (address) config.address = address;
    }
    if (kind === "azure" || kind === "hetzner" || kind === "digitalocean") {
      if (address) config.address = address;
    }
    if (supportsCloudConnectionDefaults(kind)) {
      if (user.trim()) config.user = user.trim();
      if (bastion.trim()) config.bastion = bastion.trim();
    }

    const trimmedName = name.trim();
    try {
      await invoke<Source>("add_source", { name: trimmedName, kind, config });
      notify(`Added source ${trimmedName}`, "success");
      showAdd = false;
      resetForm();
      await load();
    } catch (error) {
      notify(`Failed to add source: ${error}`, "error");
    }
  }

  async function syncSource(source: Source, dryRun: boolean) {
    busy = source.name;
    try {
      const report = await invoke<SyncReport>("sync_source", {
        name: source.name,
        dryRun,
      });
      reports = { ...reports, [source.name]: report };
      notify(dryRun ? `Preview ready for ${source.name}` : `Synced ${source.name}`, "success");
      if (!dryRun) await load();
    } catch (error) {
      notify(`Sync failed: ${error}`, "error");
    } finally {
      busy = null;
    }
  }

  async function removeSource(source: Source) {
    try {
      await invoke("remove_source", { name: source.name, deleteHosts });
      notify(`Removed source ${source.name}`, "success");
      removeTarget = null;
      deleteHosts = false;
      await load();
    } catch (error) {
      notify(`Failed to remove source: ${error}`, "error");
    }
  }
</script>

<div class="settings-page">
  <div class="flex flex-wrap items-center justify-between gap-3">
    <h2 class="settings-group-title !mb-0">Inventory sources</h2>
    <button type="button" class="btn btn-secondary" onclick={() => (showAdd = !showAdd)}>
      {#if showAdd}<X size={14} /> Cancel{:else}<Plus size={14} /> Add source{/if}
    </button>
  </div>

  {#if showAdd}
    <div class="settings-group">
      <div class="setting-row">
        <div class="setting-row-main">
          <label class="setting-title" for="source-name">Name</label>
          <span class="setting-meta">Unique name used by <code>bssh source sync</code>.</span>
        </div>
        <div class="setting-control">
          <input id="source-name" type="text" class="input w-56" bind:value={name} placeholder="aws-prod" />
        </div>
      </div>

      <div class="setting-row">
        <div class="setting-row-main">
          <label class="setting-title" for="source-kind">Kind</label>
          <span class="setting-meta">Where hosts are discovered from.</span>
        </div>
        <div class="setting-control">
          <CustomSelect
            id="source-kind"
            ariaLabel="Kind"
            class="w-56"
            size="md"
            options={kindOptions}
            value={kind}
            onChange={handleKindChange}
          />
        </div>
      </div>

      {#if kind === "ssh-config"}
        <div class="setting-row">
          <div class="setting-row-main">
            <label class="setting-title" for="source-ssh-config-path">Config file</label>
            <span class="setting-meta">Defaults to ~/.ssh/config.</span>
          </div>
          <div class="setting-control">
            <input id="source-ssh-config-path" type="text" class="input input-mono w-56" bind:value={path} placeholder="~/.ssh/config" />
          </div>
        </div>
      {:else if kind === "ansible"}
        <div class="setting-row">
          <div class="setting-row-main">
            <label class="setting-title" for="source-ansible-inventory">Inventory path</label>
            <span class="setting-meta">Passed to <code>ansible-inventory -i</code>.</span>
          </div>
          <div class="setting-control">
            <input id="source-ansible-inventory" type="text" class="input input-mono w-56" bind:value={inventory} placeholder="./inventory.yml" />
          </div>
        </div>
      {:else if kind === "tailscale"}
        <label class="setting-row cursor-pointer">
          <span class="setting-row-main">
            <span class="setting-title">Include offline peers</span>
            <span class="setting-meta">Offline devices are skipped by default.</span>
          </span>
          <span class="setting-control">
            <input type="checkbox" class="switch" bind:checked={includeOffline} />
          </span>
        </label>
      {:else if kind === "aws"}
        <div class="setting-row">
          <div class="setting-row-main">
            <label class="setting-title" for="source-aws-regions">Regions</label>
            <span class="setting-meta">Comma-separated, e.g. eu-west-1,us-east-1.</span>
          </div>
          <div class="setting-control">
            <input id="source-aws-regions" type="text" class="input w-56" bind:value={regions} placeholder="eu-west-1" />
          </div>
        </div>
        <div class="setting-row">
          <div class="setting-row-main">
            <label class="setting-title" for="source-aws-profile">Profile</label>
            <span class="setting-meta">Optional AWS CLI profile.</span>
          </div>
          <div class="setting-control">
            <input id="source-aws-profile" type="text" class="input w-56" bind:value={profile} placeholder="default" />
          </div>
        </div>
        <div class="setting-row">
          <div class="setting-row-main">
            <label class="setting-title" for="source-aws-address">Address</label>
            <span class="setting-meta">Which address of each instance to connect to.</span>
          </div>
          <div class="setting-control">
            <CustomSelect
              id="source-aws-address"
              ariaLabel="Address"
              class="w-56"
              size="md"
              options={awsAddressOptions}
              value={address || "private"}
              onChange={(value) => (address = value)}
            />
          </div>
        </div>
      {:else if kind === "gcp"}
        <div class="setting-row">
          <div class="setting-row-main">
            <label class="setting-title" for="source-gcp-project">Project</label>
            <span class="setting-meta">GCP project id.</span>
          </div>
          <div class="setting-control">
            <input id="source-gcp-project" type="text" class="input w-56" bind:value={project} placeholder="my-project" />
          </div>
        </div>
        <div class="setting-row">
          <div class="setting-row-main">
            <label class="setting-title" for="source-gcp-address">Address</label>
            <span class="setting-meta">Which address of each instance to connect to.</span>
          </div>
          <div class="setting-control">
            <CustomSelect
              id="source-gcp-address"
              ariaLabel="Address"
              class="w-56"
              size="md"
              options={gcpAddressOptions}
              value={address || "internal"}
              onChange={(value) => (address = value)}
            />
          </div>
        </div>
      {:else if kind === "terraform"}
        <div class="setting-row">
          <div class="setting-row-main">
            <label class="setting-title" for="source-terraform-path">State file</label>
            <span class="setting-meta">Optional <code>.tfstate</code> path; leave empty to run <code>terraform show -json</code>.</span>
          </div>
          <div class="setting-control">
            <input
              id="source-terraform-path"
              type="text"
              class="input input-mono w-56"
              bind:value={path}
              placeholder="./terraform.tfstate"
            />
          </div>
        </div>
        <div class="setting-row">
          <div class="setting-row-main">
            <label class="setting-title" for="source-terraform-address">Address</label>
            <span class="setting-meta">Preferred IP attribute for discovered VM resources.</span>
          </div>
          <div class="setting-control">
            <CustomSelect
              id="source-terraform-address"
              ariaLabel="Address"
              class="w-56"
              size="md"
              options={privateDefaultAddressOptions}
              value={address || "private"}
              onChange={(value) => (address = value)}
            />
          </div>
        </div>
      {:else if kind === "kubernetes"}
        <div class="setting-row">
          <div class="setting-row-main">
            <label class="setting-title" for="source-k8s-context">Kubectl context</label>
            <span class="setting-meta">Optional <code>--context</code> passed to <code>kubectl get nodes</code>.</span>
          </div>
          <div class="setting-control">
            <input
              id="source-k8s-context"
              type="text"
              class="input input-mono w-56"
              bind:value={profile}
              placeholder="Current context"
            />
          </div>
        </div>
        <div class="setting-row">
          <div class="setting-row-main">
            <label class="setting-title" for="source-k8s-address">Node address</label>
            <span class="setting-meta">InternalIP or ExternalIP from each node's status.</span>
          </div>
          <div class="setting-control">
            <CustomSelect
              id="source-k8s-address"
              ariaLabel="Node address"
              class="w-56"
              size="md"
              options={gcpAddressOptions}
              value={address || "internal"}
              onChange={(value) => (address = value)}
            />
          </div>
        </div>
      {:else if kind === "azure"}
        <div class="setting-row">
          <div class="setting-row-main">
            <label class="setting-title" for="source-azure-address">Address</label>
            <span class="setting-meta">Discovers running VMs via <code>az vm list -d</code>.</span>
          </div>
          <div class="setting-control">
            <CustomSelect
              id="source-azure-address"
              ariaLabel="Address"
              class="w-56"
              size="md"
              options={privateDefaultAddressOptions}
              value={address || "private"}
              onChange={(value) => (address = value)}
            />
          </div>
        </div>
      {:else if kind === "hetzner"}
        <div class="setting-row">
          <div class="setting-row-main">
            <label class="setting-title" for="source-hetzner-address">Address</label>
            <span class="setting-meta">Discovers servers via <code>hcloud server list</code>.</span>
          </div>
          <div class="setting-control">
            <CustomSelect
              id="source-hetzner-address"
              ariaLabel="Address"
              class="w-56"
              size="md"
              options={publicDefaultAddressOptions}
              value={address || "public"}
              onChange={(value) => (address = value)}
            />
          </div>
        </div>
      {:else if kind === "digitalocean"}
        <div class="setting-row">
          <div class="setting-row-main">
            <label class="setting-title" for="source-do-address">Address</label>
            <span class="setting-meta">Discovers droplets via <code>doctl compute droplet list</code>.</span>
          </div>
          <div class="setting-control">
            <CustomSelect
              id="source-do-address"
              ariaLabel="Address"
              class="w-56"
              size="md"
              options={publicDefaultAddressOptions}
              value={address || "public"}
              onChange={(value) => (address = value)}
            />
          </div>
        </div>
      {/if}

      {#if supportsCloudConnectionDefaults(kind)}
        <div class="setting-row">
          <div class="setting-row-main">
            <label class="setting-title" for="source-ssh-user">SSH user</label>
            <span class="setting-meta">Falls back to the app default user.</span>
          </div>
          <div class="setting-control">
            <input id="source-ssh-user" type="text" class="input w-56" bind:value={user} placeholder="deploy" />
          </div>
        </div>
        <div class="setting-row">
          <div class="setting-row-main">
            <label class="setting-title" for="source-bastion">Bastion or cloud route</label>
            <span class="setting-meta">Jump host or cloud URI (<code>ssm://</code>, <code>iap://</code>, <code>cloudflared://</code>, <code>az-bastion://</code>).</span>
          </div>
          <div class="setting-control">
            <input id="source-bastion" type="text" class="input input-mono w-56" bind:value={bastion} placeholder="bastion.example.com" />
          </div>
        </div>
      {/if}

      <div class="setting-row">
        <span class="setting-row-main"></span>
        <div class="setting-control">
          <button type="button" class="btn btn-primary" onclick={addSource} disabled={!canAdd}>
            <Plus size={14} />
            Add source
          </button>
        </div>
      </div>
    </div>
  {/if}

  {#if loading}
    <p class="text-sm text-muted">Loading sources…</p>
  {:else if sources.length === 0}
    <div class="settings-group">
      <div class="setting-row">
        <div class="setting-row-main">
          <span class="setting-title">No sources yet</span>
          <span class="setting-meta">Add a source, then preview or sync its hosts.</span>
        </div>
      </div>
    </div>
  {:else}
    <div class="settings-group">
      {#each sources as source (source.id)}
        <div class="setting-row" data-source-row={source.name}>
          <div class="setting-row-main">
            <span class="setting-title flex flex-wrap items-center gap-1.5">
              {source.name}
              <span class="badge {kindBadgeClass(source.kind)}" data-source-kind={source.kind}>
                {kindLabel(source.kind)}
              </span>
              {#if (source.stale ?? 0) > 0}
                <span class="badge badge-warning">{source.stale} stale</span>
              {/if}
            </span>
            <span class="setting-meta">
              {plural(source.hosts ?? 0, "host")} ·
              {source.last_sync_at ? `synced ${formatRelative(source.last_sync_at)}` : "never synced"}
            </span>
            {#if source.last_sync_error}
              <span class="text-xs text-error">Last sync failed: {source.last_sync_error}</span>
            {/if}
            {#if reports[source.name]}
              {@const report = reports[source.name]}
              {@const chips = reportChips(report)}
              <div class="mt-1 flex flex-wrap items-center gap-1.5 text-xs">
                <span class="text-muted">{report.dry_run ? "Preview (nothing written yet):" : "Synced:"}</span>
                {#each chips as chip (chip.label)}
                  <span class="badge {chip.cls}">{chip.label}</span>
                {:else}
                  <span class="text-muted">no changes</span>
                {/each}
                {#if report.dry_run && chips.length > 0}
                  <button
                    type="button"
                    class="btn btn-primary btn-sm"
                    disabled={busy === source.name}
                    onclick={() => syncSource(source, false)}
                  >
                    Apply
                  </button>
                {/if}
              </div>
              {#if report.renamed.length > 0}
                <span class="text-xs text-muted">
                  Name taken, added as: {report.renamed.map(([from, to]) => `${from} → ${to}`).join(", ")}
                </span>
              {/if}
            {/if}
          </div>
          <div class="setting-control">
            {#if source.kind === "team"}
              <!-- Team vaults sync from the Teams view or CLI. -->
              <span class="setting-meta">Synced from the Teams view or <code>bssh teams sync</code></span>
            {:else}
              <button
                type="button"
                class="btn btn-ghost"
                disabled={busy === source.name}
                onclick={() => syncSource(source, true)}
              >
                <Eye size={14} />
                Preview
              </button>
              <button
                type="button"
                class="btn btn-secondary"
                disabled={busy === source.name}
                onclick={() => syncSource(source, false)}
              >
                <RefreshCw size={14} />
                Sync
              </button>
            {/if}
            <button
              type="button"
              class="btn btn-ghost"
              onclick={() => {
                removeTarget = source;
                deleteHosts = false;
              }}
            >
              <Trash2 size={14} />
              Remove
            </button>
          </div>
        </div>

        {#if removeTarget?.id === source.id}
          <div class="setting-row">
            <div class="setting-row-main">
              <span class="setting-title">Remove {source.name}?</span>
              <label class="setting-meta mt-1 flex cursor-pointer items-center gap-2">
                <input type="checkbox" class="checkbox" bind:checked={deleteHosts} />
                <span>Also delete the {plural(source.hosts ?? 0, "connection")} it owns (otherwise they stay as manual hosts)</span>
              </label>
            </div>
            <div class="setting-control">
              <button type="button" class="btn btn-ghost" onclick={() => (removeTarget = null)}>
                Cancel
              </button>
              <button type="button" class="btn btn-danger" onclick={() => removeSource(source)}>
                Remove
              </button>
            </div>
          </div>
        {/if}
      {/each}
    </div>
  {/if}

  <p class="-mt-3 text-xs text-muted">
    Manual connections are never modified. Hosts missing from a sync are marked stale and only
    deleted by <code>bssh source sync --prune</code>.
  </p>
</div>
