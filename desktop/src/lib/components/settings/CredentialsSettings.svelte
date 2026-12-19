<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import ModalShell from "$lib/components/ui/ModalShell.svelte";
  import { notify } from "$lib/stores/notifications.svelte";
  import { clarifyCredentialError } from "$lib/errors";

  interface VaultStatus {
    locked: boolean;
    unlocked: boolean;
    hasCredentials: boolean;
    envPassphrase: boolean;
  }

  interface HostCredential {
    connectionId: string;
    name: string;
    host: string;
    user: string;
    hasBastion: boolean;
    stored: boolean;
  }

  let status = $state<VaultStatus | null>(null);
  let hosts = $state<HostCredential[]>([]);
  let passphrase = $state("");
  let busy = $state(false);
  let error = $state("");
  let editor = $state<{ host: HostCredential; bastion: boolean } | null>(null);
  let password = $state("");

  async function refresh() {
    try {
      status = await invoke<VaultStatus>("credentials_vault_status");
      hosts = await invoke<HostCredential[]>("credentials_list");
      error = "";
    } catch (e: unknown) {
      error = clarifyCredentialError(e);
    }
  }

  onMount(() => {
    void refresh();
  });

  async function unlock() {
    if (!passphrase) {
      error = "Enter the credential vault passphrase.";
      return;
    }
    busy = true;
    error = "";
    try {
      status = await invoke<VaultStatus>("credentials_unlock", { passphrase });
      passphrase = "";
      notify("Credential vault unlocked", "success");
      await refresh();
    } catch (e: unknown) {
      error = clarifyCredentialError(e);
    } finally {
      busy = false;
    }
  }

  async function lock() {
    busy = true;
    error = "";
    try {
      status = await invoke<VaultStatus>("credentials_lock");
      notify("Credential vault locked", "success");
    } catch (e: unknown) {
      error = clarifyCredentialError(e);
    } finally {
      busy = false;
    }
  }

  function openEditor(host: HostCredential, bastion: boolean) {
    editor = { host, bastion };
    password = "";
    error = "";
  }

  async function savePassword() {
    if (!editor) return;
    if (!password) {
      error = "Password cannot be empty.";
      return;
    }
    busy = true;
    error = "";
    try {
      await invoke("credentials_set", {
        connectionId: editor.host.connectionId,
        password,
        bastion: editor.bastion,
      });
      password = "";
      editor = null;
      notify("Password stored", "success");
      await refresh();
    } catch (e: unknown) {
      error = clarifyCredentialError(e);
    } finally {
      busy = false;
    }
  }

  async function forget(host: HostCredential) {
    busy = true;
    error = "";
    try {
      await invoke("credentials_forget", { connectionId: host.connectionId });
      notify(`Removed stored password for ${host.name}`, "success");
      await refresh();
    } catch (e: unknown) {
      error = clarifyCredentialError(e);
    } finally {
      busy = false;
    }
  }

  const stateLabel = $derived.by(() => {
    if (!status) return "Checking vault…";
    if (status.envPassphrase) return "Unlocked by BSSH_CREDENTIAL_PASSPHRASE";
    if (status.unlocked) return "Unlocked for this app session";
    if (status.hasCredentials) return "Locked";
    return "No stored passwords yet";
  });
</script>

<div class="settings-page">
  <section>
    <h2 class="settings-group-title">Password vault</h2>
    <div class="settings-group">
      <div class="setting-row">
        <div class="setting-row-main">
          <span class="setting-title">Vault state</span>
          <span class="setting-meta">{stateLabel}. Stored passwords stay encrypted on disk and never appear in logs.</span>
        </div>
        <span class="tag">{status?.unlocked ? "Unlocked" : "Locked"}</span>
      </div>
      {#if status && !status.unlocked}
        <div class="setting-row">
          <div class="setting-row-main">
            <label class="setting-title" for="settings-vault-passphrase">Unlock vault</label>
            <span class="setting-meta">Needed before Console, Files, tunnels, or AI agents can use a stored password. The first unlock also creates the vault.</span>
          </div>
          <div class="setting-control flex items-center gap-2">
            <input
              id="settings-vault-passphrase"
              type="password"
              autocomplete="off"
              class="input w-56"
              bind:value={passphrase}
              disabled={busy}
              onkeydown={(e) => {
                if (e.key === "Enter") void unlock();
              }}
            />
            <button type="button" class="btn btn-primary" disabled={busy} onclick={() => void unlock()}>
              Unlock
            </button>
          </div>
        </div>
      {:else if status?.unlocked && !status.envPassphrase}
        <div class="setting-row">
          <div class="setting-row-main">
            <span class="setting-title">Lock vault</span>
            <span class="setting-meta">Forget the passphrase in this app until you unlock it again.</span>
          </div>
          <button type="button" class="btn btn-secondary" disabled={busy} onclick={() => void lock()}>
            Lock
          </button>
        </div>
      {/if}
      {#if error && !editor}
        <p class="field-error px-3 pb-3" role="alert">{error}</p>
      {/if}
    </div>
  </section>

  <section>
    <h2 class="settings-group-title">Host passwords</h2>
    <div class="settings-group">
      {#if hosts.length === 0}
        <div class="setting-row">
          <span class="setting-meta">No hosts in this profile yet.</span>
        </div>
      {:else}
        {#each hosts as host (host.connectionId)}
          <div class="setting-row">
            <div class="setting-row-main">
              <span class="setting-title">{host.name}</span>
              <span class="setting-meta font-mono">{host.user}@{host.host}</span>
            </div>
            <div class="setting-control flex items-center gap-2">
              <span class="tag">{host.stored ? "Stored" : "None"}</span>
              <button
                type="button"
                class="btn btn-secondary btn-sm"
                disabled={busy || !status?.unlocked}
                title={status?.unlocked ? "Store a password for this host" : "Unlock the vault first"}
                onclick={() => openEditor(host, false)}
              >
                Set
              </button>
              {#if host.hasBastion}
                <button
                  type="button"
                  class="btn btn-secondary btn-sm"
                  disabled={busy || !status?.unlocked}
                  title={status?.unlocked ? "Store a bastion password" : "Unlock the vault first"}
                  onclick={() => openEditor(host, true)}
                >
                  Bastion
                </button>
              {/if}
              {#if host.stored}
                <button type="button" class="btn btn-ghost btn-sm" disabled={busy} onclick={() => void forget(host)}>
                  Forget
                </button>
              {/if}
            </div>
          </div>
        {/each}
      {/if}
    </div>
  </section>
</div>

{#if editor}
  <ModalShell
    open={true}
    title={editor.bastion ? "Bastion password" : "Host password"}
    width="form"
    onClose={() => {
      editor = null;
      password = "";
    }}
  >
    <div class="modal-header">
      <h2 class="modal-title">{editor.bastion ? "Bastion password" : "Host password"}</h2>
    </div>
    <div class="modal-body flex flex-col gap-3">
      <p class="type-meta">{editor.host.name} · {editor.host.user}@{editor.host.host}</p>
      <label class="setting-title" for="settings-host-password">Password</label>
      <input
        id="settings-host-password"
        type="password"
        autocomplete="off"
        class="input"
        bind:value={password}
        data-autofocus
        onkeydown={(e) => {
          if (e.key === "Enter") void savePassword();
        }}
      />
      {#if error}
        <p class="field-error" role="alert">{error}</p>
      {/if}
    </div>
    <div class="modal-footer">
      <button
        type="button"
        class="btn btn-secondary"
        onclick={() => {
          editor = null;
          password = "";
        }}
      >
        Cancel
      </button>
      <button type="button" class="btn btn-primary" disabled={busy} onclick={() => void savePassword()}>
        Save password
      </button>
    </div>
  </ModalShell>
{/if}
