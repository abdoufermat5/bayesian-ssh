<script lang="ts">
  import {
    Check,
    ChevronsUpDown,
    FolderCog,
    KeyRound,
    Layers,
    PanelLeftClose,
    PanelLeftOpen,
    Server,
    Settings,
    Ticket,
  } from "lucide-svelte";
  import { attentionCount } from "$lib/stores/attention.svelte";
  import { aiPendingCount } from "$lib/stores/ai.svelte";
  import { GLOBAL_SHORTCUTS, viewDigit } from "$lib/shortcuts";
  import { VIEW_META, viewEnabled } from "$lib/viewMeta";
  import type { AppTab, DesktopSettings, EnvInfo } from "$lib/types";

  type KerberosHealth = "missing" | "expired" | "warning" | "valid" | "unavailable";

  interface Props {
    activeTab: AppTab;
    onTabChange: (tab: AppTab) => void;
    environments: EnvInfo[];
    activeEnv: string;
    onSwitchEnv: (name: string) => void;
    onShowEnvModal: () => void;
    sidebarCollapsed: boolean;
    onToggleSidebar: () => void;
    terminalCount: number;
    externalSessionCount: number;
    agentActive: boolean;
    agentKeys: string[];
    onStartAgent?: () => void;
    onShowAgentModal: () => void;
    kerberosHealth: KerberosHealth;
    /** False until a connection uses Kerberos: the indicator stays hidden. */
    kerberosInUse: boolean;
    kerberosRemainingLabel: string;
    onShowKerberosModal: () => void;
    onShowSessionManager: () => void;
    settings: DesktopSettings;
  }

  let {
    activeTab,
    onTabChange,
    environments,
    activeEnv,
    onSwitchEnv,
    onShowEnvModal,
    sidebarCollapsed,
    onToggleSidebar,
    terminalCount,
    externalSessionCount,
    agentActive,
    agentKeys,
    onShowAgentModal,
    kerberosHealth,
    kerberosInUse,
    kerberosRemainingLabel,
    onShowKerberosModal,
    onShowSessionManager,
    settings,
  }: Props = $props();

  type NavItem = {
    id: string;
    tab: AppTab;
    icon: typeof Server;
    label: string;
    badge?: number;
    attention?: number;
    key: string | null;
    /** Overrides "this tab is showing" (Console spans connections and terminals). */
    active?: boolean;
    /** Overrides the tab opened on click (Console opens live terminals when any exist). */
    target?: AppTab;
    onSelect?: () => void;
  };

  function navItem(tab: Exclude<AppTab, "settings">, extra: Partial<NavItem> = {}): NavItem {
    const { label, icon } = VIEW_META[tab];
    return { id: tab, tab, icon, label, key: viewDigit(tab), ...extra };
  }

  function navTitle(item: NavItem): string {
    const base = item.key ? `${item.label} (${item.key})` : item.label;
    return item.badge && item.badge > 0 ? `${base} · ${item.badge} live` : base;
  }

  // Three console sections, Operate / Secure / Review; the digit shortcuts
  // (shown in each tooltip and keycap) run 1..7 down the list per VIEW_ORDER.
  const sections = $derived<{ label: string; items: NavItem[] }[]>([
    {
      label: "Operate",
      items: [
        navItem("connections", {
          badge: terminalCount,
          active: activeTab === "connections" || activeTab === "terminals",
          // appState lands on the host list when no tab is open.
          target: "terminals",
        }),
        ...(viewEnabled("sftp", settings) ? [navItem("sftp")] : []),
        navItem("ai", {
          attention: aiPendingCount(),
        }),
      ],
    },
    {
      label: "Secure",
      items: [
        navItem("keys", { attention: attentionCount("keys") }),
        navItem("audit"),
        navItem("teams", { attention: attentionCount("teams") }),
      ],
    },
    {
      label: "Review",
      items: [navItem("history")],
    },
  ]);

  const settingsHint = (GLOBAL_SHORTCUTS.find((s) => s.id === "settings")?.combos[0] ?? []).join("+");

  let profileMenuOpen = $state(false);
  let profileRoot = $state<HTMLDivElement>();

  function onWindowPointerDown(e: PointerEvent) {
    if (profileMenuOpen && profileRoot && !profileRoot.contains(e.target as Node)) {
      profileMenuOpen = false;
    }
  }

  function onWindowKeydown(e: KeyboardEvent) {
    if (profileMenuOpen && e.key === "Escape") {
      e.stopPropagation();
      profileMenuOpen = false;
    }
  }

  const kerberosTone = $derived(
    kerberosHealth === "valid" ? "success" : kerberosHealth === "warning" ? "warning" : "error",
  );
  const kerberosLabel = $derived(
    kerberosHealth === "valid" || kerberosHealth === "warning"
      ? kerberosRemainingLabel
      : kerberosHealth === "expired"
        ? "Expired"
        : "No ticket",
  );
</script>

<svelte:window onpointerdown={onWindowPointerDown} onkeydown={onWindowKeydown} />

<aside
  class="sidebar"
  style="width: {sidebarCollapsed ? 'var(--sidebar-w-collapsed)' : 'var(--sidebar-w)'}"
  aria-label="Sidebar"
>
  <!-- Profile switcher -->
  <div class="relative px-2.5 pb-1 pt-1" bind:this={profileRoot}>
    <button
      type="button"
      class="flex h-10 w-full cursor-pointer items-center gap-2.5 rounded-md px-1.5 py-1 text-left transition-colors duration-fast hover:bg-surface-hover
        {sidebarCollapsed ? 'justify-center' : ''}"
      onclick={() => (profileMenuOpen = !profileMenuOpen)}
      aria-haspopup="menu"
      aria-expanded={profileMenuOpen}
      aria-label={`Profile: ${activeEnv}`}
      title={`Profile: ${activeEnv}`}
    >
      <span
        class="flex size-6 shrink-0 items-center justify-center rounded-md bg-surface-active text-2xs font-semibold uppercase text-primary"
      >
        {activeEnv.slice(0, 1)}
      </span>
      {#if !sidebarCollapsed}
        <span class="flex min-w-0 flex-1 flex-col leading-tight">
          <span class="eyebrow">Profile</span>
          <span class="mono truncate text-sm text-primary">{activeEnv}</span>
        </span>
        <ChevronsUpDown size={14} class="shrink-0 text-muted" />
      {/if}
    </button>

    {#if profileMenuOpen}
      <div
        class="popover absolute left-2.5 top-full mt-1 w-[220px]"
        role="menu"
        aria-label="Profiles"
      >
        <div class="section-label px-2 pb-1 pt-1.5">Profiles</div>
        {#each environments as env (env.name)}
          <button
            type="button"
            role="menuitemradio"
            aria-checked={env.name === activeEnv}
            class="menu-item"
            onclick={() => {
              profileMenuOpen = false;
              if (env.name !== activeEnv) onSwitchEnv(env.name);
            }}
          >
            <span class="flex size-5 items-center justify-center rounded-sm bg-surface-active text-2xs font-semibold uppercase">
              {env.name.slice(0, 1)}
            </span>
            <span class="truncate">{env.name}</span>
            {#if env.name === activeEnv}
              <Check size={14} class="ml-auto text-accent" />
            {/if}
          </button>
        {/each}
        <div class="menu-separator" role="separator"></div>
        <button
          type="button"
          role="menuitem"
          class="menu-item"
          onclick={() => {
            profileMenuOpen = false;
            onShowEnvModal();
          }}
        >
          <FolderCog size={14} />
          Manage profiles…
        </button>
      </div>
    {/if}
  </div>

  <!-- Navigation -->
  <nav
    class="flex min-h-0 flex-1 flex-col overflow-y-auto px-2.5 pb-2 scrollbar-none {sidebarCollapsed ? 'pt-1.5' : ''}"
    aria-label="Main navigation"
  >
    {#each sections as section, idx (section.label)}
      {#if sidebarCollapsed}
        {#if idx > 0}
          <div class="mx-2 my-2.5 h-px bg-border"></div>
        {/if}
      {:else}
        <div class="nav-section-label eyebrow">{section.label}</div>
      {/if}
      <div class="nav-section">
        {#each section.items as item (item.id)}
          {@const active = item.active ?? activeTab === item.tab}
          <button
            type="button"
            class="nav-item {active ? 'nav-item-active' : ''} {sidebarCollapsed ? 'nav-item-collapsed' : ''}"
            onclick={() => {
              item.onSelect?.();
              onTabChange(item.target ?? item.tab);
            }}
            title={navTitle(item)}
            aria-keyshortcuts={item.key ?? undefined}
            aria-label={item.attention
              ? `${item.label}, ${item.attention} ${item.attention === 1 ? "item needs" : "items need"} attention`
              : item.badge
                ? `${item.label}, ${item.badge}`
                : item.label}
            aria-current={active ? "page" : undefined}
          >
            <item.icon size={16} strokeWidth={1.75} class={active ? "text-primary" : "text-muted"} aria-hidden="true" />
            {#if !sidebarCollapsed}
              <span class="truncate">{item.label}</span>
              {#if item.attention}
                <span class="count ml-auto bg-warning/15 text-warning" aria-hidden="true">{item.attention}</span>
              {:else if item.badge}
                <span class="count ml-auto {active ? 'bg-accent/15 text-accent' : ''}" aria-hidden="true">{item.badge}</span>
              {/if}
            {:else if item.attention}
              <span class="absolute right-1.5 top-1.5 size-2 rounded-full bg-warning ring-2 ring-chrome" aria-hidden="true"></span>
            {:else if item.badge}
              <span class="absolute right-1.5 top-1.5 size-1.5 rounded-full bg-accent" aria-hidden="true"></span>
            {/if}
          </button>
        {/each}
      </div>
    {/each}
  </nav>

  <!-- Status + settings -->
  <div class="flex flex-col gap-px px-2.5 pb-2.5">
    {#if externalSessionCount > 0}
      <button
        type="button"
        class="nav-item {sidebarCollapsed ? 'nav-item-collapsed' : ''}"
        onclick={onShowSessionManager}
        title="Background sessions"
        aria-label="Background sessions"
      >
        <Layers size={16} strokeWidth={1.75} />
        {#if !sidebarCollapsed}
          <span class="truncate">Background</span>
          <span class="mono ml-auto text-xs tabular-nums text-accent">{externalSessionCount}</span>
        {/if}
      </button>
    {/if}

    <button
      type="button"
      class="nav-item {sidebarCollapsed ? 'nav-item-collapsed' : ''}"
      onclick={onShowAgentModal}
      title={agentActive ? `SSH agent · ${agentKeys.length} ${agentKeys.length === 1 ? "key" : "keys"} loaded` : "SSH agent · Off"}
      aria-label={agentActive ? `SSH agent, ${agentKeys.length} ${agentKeys.length === 1 ? "key" : "keys"} loaded` : "SSH agent, off"}
    >
      <span class="relative flex size-4 items-center justify-center" aria-hidden="true">
        <KeyRound size={16} strokeWidth={1.75} class="text-muted" />
        <span class="status-dot status-dot-sm absolute -bottom-0.5 -right-0.5 ring-2 ring-chrome {agentActive ? 'status-dot-success' : 'status-dot-offline'}"></span>
      </span>
      {#if !sidebarCollapsed}
        <span class="truncate">SSH agent</span>
        <span class="mono ml-auto text-xs tabular-nums text-muted">
          {agentActive ? `${agentKeys.length} key${agentKeys.length === 1 ? "" : "s"}` : "Off"}
        </span>
      {/if}
    </button>

    {#if kerberosInUse && kerberosHealth !== "unavailable"}
      <button
        type="button"
        class="nav-item {sidebarCollapsed ? 'nav-item-collapsed' : ''}"
        onclick={onShowKerberosModal}
        title={`Kerberos · ${kerberosLabel}`}
        aria-label={`Kerberos ticket, ${kerberosLabel}`}
      >
        <span class="relative flex size-4 items-center justify-center" aria-hidden="true">
          <Ticket size={16} strokeWidth={1.75} class="text-muted" />
          <span class="status-dot status-dot-sm absolute -bottom-0.5 -right-0.5 ring-2 ring-chrome status-dot-{kerberosTone}"></span>
        </span>
        {#if !sidebarCollapsed}
          <span class="truncate">Kerberos</span>
          <span class="mono ml-auto truncate text-xs tabular-nums {kerberosTone === 'success' ? 'text-muted' : kerberosTone === 'warning' ? 'text-warning' : 'text-error'}">
            {kerberosLabel}
          </span>
        {/if}
      </button>
    {/if}

    <div class="mx-1 my-1.5 h-px bg-border"></div>

    <div class="flex items-center gap-px {sidebarCollapsed ? 'flex-col' : ''}">
      <button
        type="button"
        class="nav-item flex-1 {activeTab === 'settings' ? 'nav-item-active' : ''} {sidebarCollapsed ? 'nav-item-collapsed' : ''}"
        onclick={() => onTabChange("settings")}
        title="Settings ({settingsHint})"
        aria-label="Settings"
        aria-current={activeTab === "settings" ? "page" : undefined}
      >
        <Settings size={16} strokeWidth={1.75} class={activeTab === "settings" ? "text-primary" : "text-muted"} />
        {#if !sidebarCollapsed}<span>Settings</span>{/if}
      </button>
      <button
        type="button"
        class="btn-icon size-8"
        onclick={onToggleSidebar}
        title={sidebarCollapsed ? "Expand sidebar" : "Collapse sidebar"}
        aria-label={sidebarCollapsed ? "Expand sidebar" : "Collapse sidebar"}
      >
        {#if sidebarCollapsed}
          <PanelLeftOpen size={16} strokeWidth={1.75} />
        {:else}
          <PanelLeftClose size={16} strokeWidth={1.75} />
        {/if}
      </button>
    </div>
  </div>
</aside>
