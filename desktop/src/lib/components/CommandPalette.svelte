<script lang="ts">
  import {
    ArrowLeftRight,
    BarChart3,
    BookmarkPlus,
    BookOpen,
    FolderOpen,
    LayoutGrid,
    Lock,
    LockOpen,
    Palette,
    Pencil,
    Plus,
    RefreshCw,
    Search,
    Server,
    Settings,
    Terminal,
    TerminalSquare,
    Upload,
    UserPlus,
    Wrench,
    X,
    Copy,
    ShieldAlert,
  } from "lucide-svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { tick, untrack } from "svelte";
  import type {
    AppTab,
    Connection,
    DesktopSettings,
    Prediction,
    SnippetItem,
    TeamAttention,
    TeamSyncResult,
    TeamsStatus,
  } from "$lib/types";
  import { getSnippetsState, loadSnippets, rankSnippets } from "$lib/stores/snippets.svelte";
  import { predictionReason } from "$lib/utils/prediction";
  import { GLOBAL_SHORTCUTS, HOST_SHORTCUTS, IS_MAC, MOD, VIEW_ORDER, viewDigit, type Shortcut } from "$lib/shortcuts";
  import { AI_REPORTS_META, VIEW_META, viewEnabled } from "$lib/viewMeta";
  import { showAiReports } from "$lib/stores/ai.svelte";
  import { SETTINGS_SECTIONS, requestSettingsSection } from "$lib/stores/settingsNav.svelte";
  import { requestTeamFocus } from "$lib/stores/attention.svelte";
  import { openFilesAt, requestFilesHost } from "$lib/stores/filesHost.svelte";
  import { getTerminalState } from "$lib/stores/terminal.svelte";
  import { TEAMS_CHANGED_EVENT } from "$lib/stores/teamsAttention.svelte";
  import { THEME_OPTIONS } from "$lib/utils/theme";
  import { toSshCommand } from "$lib/utils/sshCommand";
  import { notify } from "$lib/stores/notifications.svelte";
  import {
    formatWorkspaceSummary,
    getWorkspacesState,
    loadWorkspaces,
    openSaveWorkspaceModal,
    openWorkspace,
    summarizeWorkspaceLayout,
  } from "$lib/stores/workspaces.svelte";

  interface Props {
    open: boolean;
    connections: Connection[];
    activeTab: AppTab;
    settings: DesktopSettings;
    onClose: () => void;
    onSelectTab: (tab: AppTab) => void;
    onConnectHost: (conn: Connection, options?: { newTab?: boolean }) => void;
    onOpenAddModal: () => void;
    onOpenBatchExec: () => void;
    onOpenUpload: () => void;
    onOpenTunnels?: () => void;
    onOpenSnippetsDrawer?: () => void;
    onRunSnippet?: (snippet: SnippetItem) => void;
    onFixPermissions: () => void;
    onOpenKeys: () => void;
    onOpenSessionManager: () => void;
    onSelectTheme: (theme: string) => void;
    onEditHost: (conn: Connection) => void;
    onCopyCommand: (text: string, id: string) => void;
    onExplainRank?: (conn: Connection, query?: string) => void;
  }

  let {
    open,
    connections,
    activeTab,
    settings,
    onClose,
    onSelectTab,
    onConnectHost,
    onOpenAddModal,
    onOpenBatchExec,
    onOpenUpload,
    onOpenTunnels,
    onOpenSnippetsDrawer,
    onRunSnippet,
    onFixPermissions,
    onOpenKeys,
    onOpenSessionManager,
    onSelectTheme,
    onEditHost,
    onCopyCommand,
    onExplainRank,
  }: Props = $props();

  type Category = "Suggested" | "Hosts" | "Snippets" | "Actions" | "Teams" | "Navigation" | "Settings" | "Themes";
  const CATEGORY_ORDER: Category[] = ["Suggested", "Hosts", "Snippets", "Actions", "Teams", "Navigation", "Settings", "Themes"];
  const snippetsState = getSnippetsState();

  const MAX_HOST_MATCHES = 50;

  interface CommandItem {
    id: string;
    title: string;
    /** Secondary text; rendered monospace when `mono` is set (host addresses). */
    subtitle?: string;
    mono?: boolean;
    /** Extra searchable text that is not displayed (tags, aliases). */
    keywords?: string;
    /** Precomputed lowercase search haystack (title + subtitle + keywords + category). */
    searchText: string;
    /** Attached host for O(1) lookup on Hosts / Suggested rows. */
    connection?: Connection;
    category: Category;
    icon: typeof Server;
    badge?: string;
    /** Shown in the default (empty query) view even when its category is otherwise search-only. */
    urgent?: boolean;
    /** Keyboard shortcut hint, one entry per key cap. */
    keys?: string[];
    action: () => void;
  }

  function buildSearchText(
    title: string,
    category: Category,
    subtitle?: string,
    keywords?: string,
  ): string {
    return `${title}\u0000${subtitle ?? ""}\u0000${keywords ?? ""}\u0000${category}`.toLowerCase();
  }

  interface CommandGroup {
    category: Category;
    start: number;
    items: CommandItem[];
  }

  const shortcut = (list: Shortcut[], id: string) => list.find((s) => s.id === id);
  /** First combo of a registry entry, as key caps. */
  const keysOf = (list: Shortcut[], id: string) => shortcut(list, id)?.combos[0];

  const terminalState = getTerminalState();
  const activeTerminalTab = $derived(terminalState.activeTab);
  const activeTerminalConn = $derived.by(() => {
    const tab = activeTerminalTab;
    if (!tab) return null;
    return tab.conn ?? connections.find((c) => c.name === tab.connectionName) ?? null;
  });

  let query = $state("");
  let selectedIndex = $state(0);
  let dialogElement = $state<HTMLElement | null>(null);
  let inputElement = $state<HTMLInputElement | null>(null);
  let listElement = $state<HTMLElement | null>(null);
  let suggestions = $state.raw<Prediction[]>([]);
  /** Teams state read when the palette opens; null until known or when unavailable. */
  let teamsInfo = $state.raw<{
    identity: boolean;
    unlocked: boolean;
    teams: { id: string; name: string; admin: boolean; pending: number }[];
  } | null>(null);

  function run(fn: () => void) {
    fn();
    onClose();
  }

  function openTeams(teamId?: string) {
    if (teamId) requestTeamFocus(teamId);
    onSelectTab("teams");
  }

  async function syncAllTeams() {
    try {
      const results = await invoke<TeamSyncResult[]>("teams_sync", { team: null });
      const ok = results.filter((r) => r.result).length;
      for (const r of results) if (r.error) notify(`${r.team}: ${r.error}`, "error");
      if (ok) notify(`Synced ${ok} ${ok === 1 ? "team" : "teams"}`, "success");
    } catch (e) {
      notify(`Sync failed: ${e}`, "error");
    }
    window.dispatchEvent(new Event(TEAMS_CHANGED_EVENT));
  }

  async function lockTeams() {
    try {
      await invoke("teams_lock");
      notify("Teams locked", "success");
    } catch (e) {
      notify(`Lock failed: ${e}`, "error");
    }
    window.dispatchEvent(new Event(TEAMS_CHANGED_EVENT));
  }

  /**
   * Teams verbs that make sense right now. Nothing here grants a key: the
   * "review" verbs only open the team, where an admin checks the device's
   * fingerprint out of band.
   */
  function teamVerbs(): CommandItem[] {
    const info = teamsInfo;
    const base = (id: string, title: string, icon: typeof Server, action: () => void, extra: Partial<CommandItem> = {}): CommandItem => {
      const keywords = extra.keywords ?? "team teams";
      return {
        id: `teams-${id}`,
        title,
        category: "Teams",
        icon,
        keywords,
        action: () => run(action),
        ...extra,
        searchText: buildSearchText(title, "Teams", extra.subtitle, keywords),
      };
    };
    // "Go to Teams" is already in Navigation.
    const items: ReturnType<typeof base>[] = [];
    if (!info?.identity) return items;
    if (!info.unlocked) {
      items.push(base("unlock", "Unlock Teams…", LockOpen, () => openTeams(), { subtitle: "Asks for your passphrase in Teams" }));
      return items;
    }
    if (info.teams.length > 0) {
      items.push(base("sync", "Sync all teams", RefreshCw, () => void syncAllTeams(), { subtitle: "bssh teams sync" }));
    }
    items.push(base("lock", "Lock Teams", Lock, () => void lockTeams(), { subtitle: "bssh teams lock" }));
    for (const t of info.teams) {
      if (t.pending > 0) {
        items.push(
          base(`review-${t.id}`, `Review waiting devices in ${t.name}`, ShieldAlert, () => openTeams(t.id), {
            subtitle: `${t.pending} ${t.pending === 1 ? "device" : "devices"} · check fingerprints before granting`,
            urgent: true,
          }),
        );
      }
      if (t.admin) {
        items.push(base(`invite-${t.id}`, `Invite to ${t.name}…`, UserPlus, () => openTeams(t.id), { keywords: "team teams invite member add" }));
      }
    }
    return items;
  }

  const workspacesState = getWorkspacesState();

  const staticItems = $derived.by((): CommandItem[] => {
    const nav = VIEW_ORDER.filter((tab) => viewEnabled(tab, settings)).map((tab) => ({
      tab,
      label: `Go to ${VIEW_META[tab as Exclude<AppTab, "settings">].label}`,
      icon: VIEW_META[tab as Exclude<AppTab, "settings">].icon,
      key: viewDigit(tab),
    }));
    nav.push({ tab: "settings", label: "Go to Settings", icon: Settings, key: null });

    const actions: Omit<CommandItem, "searchText">[] = [
      ...(activeTerminalTab && activeTerminalConn && viewEnabled("sftp", settings)
        ? [
            {
              id: "act-browse-files-here",
              title: "Browse files here",
              subtitle: `${activeTerminalConn.name}:${activeTerminalTab.lastCwd ?? "~"}`,
              keywords: `sftp files cwd folder directory terminal ${activeTerminalConn.name} ${activeTerminalTab.lastCwd ?? ""}`,
              category: "Actions" as const,
              icon: FolderOpen,
              action: () => run(() => openFilesAt(activeTerminalConn.id, activeTerminalTab.lastCwd)),
            },
          ]
        : []),
      {
        id: "act-new-server",
        title: "New host",
        subtitle: "Add an SSH host",
        category: "Actions",
        icon: Plus,
        keys: keysOf(GLOBAL_SHORTCUTS, "new-host"),
        action: () => run(onOpenAddModal),
      },
      {
        id: "act-batch-exec",
        title: "Run command on hosts",
        subtitle: "Batch execution with dry run",
        keywords: "batch multi exec",
        category: "Actions",
        icon: Terminal,
        action: () => run(onOpenBatchExec),
      },
      ...(onOpenSnippetsDrawer
        ? [
            {
              id: "act-snippets-drawer",
              title: "Snippets drawer",
              subtitle: "Browse, edit and insert reusable commands",
              keywords: "snippet snippets runbook runbooks drawer commands",
              category: "Actions" as Category,
              icon: BookOpen,
              action: () => run(onOpenSnippetsDrawer),
            },
          ]
        : []),
      {
        id: "act-upload-files",
        title: "Upload files…",
        subtitle: "Copy files or folders to several hosts",
        keywords: "upload scp sftp transfer multi",
        category: "Actions",
        icon: Upload,
        action: () => run(onOpenUpload),
      },
      {
        id: "act-sessions",
        title: "Manage sessions",
        subtitle: "Open tabs, pop-outs and detached sessions",
        category: "Actions",
        icon: TerminalSquare,
        action: () => run(onOpenSessionManager),
      },
      ...(onOpenTunnels
        ? [
            {
              id: "act-tunnels",
              title: "Manage tunnels",
              subtitle: "Open the Console tunnels drawer for -L, -R, and SOCKS5 forwards",
              keywords: "tunnel tunnels port forward socks5 proxy local remote",
              category: "Actions" as const,
              icon: ArrowLeftRight,
              action: () => run(onOpenTunnels),
            },
          ]
        : []),
      {
        id: "act-save-workspace",
        title: "Save current layout…",
        subtitle: "Save open tabs, groups and splits as a workspace",
        keywords: "workspace layout save panes splits tabs",
        category: "Actions",
        icon: BookmarkPlus,
        action: () =>
          run(() => {
            openSaveWorkspaceModal();
          }),
      },
      ...workspacesState.items.map((ws): Omit<CommandItem, "searchText"> => {
        const summary = formatWorkspaceSummary(summarizeWorkspaceLayout(ws.layout_json));
        return {
          id: `workspace-${ws.id}`,
          title: `Open workspace: ${ws.name}`,
          subtitle: ws.description ? `${ws.description} · ${summary}` : summary,
          keywords: `workspace layout open ${ws.name} ${ws.description ?? ""}`,
          category: "Actions",
          icon: LayoutGrid,
          action: () =>
            run(() => {
              void openWorkspace(ws, connections);
            }),
        };
      }),
      {
        id: "act-fix-perms",
        title: "Fix key permissions",
        subtitle: "chmod 600 on keys, 700 on ~/.ssh",
        category: "Actions",
        icon: Wrench,
        action: () => run(onFixPermissions),
      },
      ...(onExplainRank && connections.length > 0
        ? [
            {
              id: "act-why-rank",
              title: "Why this rank?",
              subtitle: `Inspect Bayesian score for ${suggestions[0]?.connection.name ?? connections[0].name}`,
              keywords: "why rank score bayesian explain prediction",
              category: "Actions" as Category,
              icon: BarChart3,
              action: () =>
                run(() => {
                  const target = suggestions[0]?.connection ?? connections[0];
                  if (target) onExplainRank(target);
                }),
            },
          ]
        : []),
    ];

    const navItems: Omit<CommandItem, "searchText">[] = nav.map((item) => ({
      id: `nav-${item.tab}`,
      title: item.label,
      subtitle:
        activeTab === item.tab || (item.tab === "connections" && activeTab === "terminals")
          ? "Current view"
          : undefined,
      category: "Navigation",
      icon: item.icon,
      keys: item.tab === "settings" ? keysOf(GLOBAL_SHORTCUTS, "settings") : item.key ? [item.key] : undefined,
      action: () => run(item.tab === "keys" ? onOpenKeys : () => onSelectTab(item.tab)),
    }));

    navItems.splice(
      navItems.findIndex((n) => n.id === "nav-ai") + 1,
      0,
      {
        id: "nav-ai-reports",
        title: AI_REPORTS_META.label,
        subtitle: "Past agent runs: what each did, step by step",
        keywords: "ai report reports agent runs audit history download",
        category: "Navigation",
        icon: AI_REPORTS_META.icon,
        action: () => run(() => (showAiReports(), onSelectTab("ai"))),
      },
    );

    const teamItems = teamVerbs();

    const themeItems: Omit<CommandItem, "searchText">[] = THEME_OPTIONS.map((t) => ({
      id: `theme-${t.id}`,
      title: `Theme: ${t.label}`,
      keywords: `switch appearance ${t.id}`,
      category: "Themes",
      icon: Palette,
      badge: settings.theme === t.id ? "Active" : undefined,
      action: () => run(() => onSelectTheme(t.id)),
    }));

    const settingsItems: Omit<CommandItem, "searchText">[] = SETTINGS_SECTIONS.map((section) => ({
      id: `settings-${section.id}`,
      title: `Settings: ${section.label}`,
      category: "Settings",
      icon: Settings,
      action: () =>
        run(() => {
          requestSettingsSection(section.id);
          onSelectTab("settings");
        }),
    }));

    const raw: Array<Omit<CommandItem, "searchText"> & { searchText?: string }> = [
      ...actions,
      ...teamItems,
      ...navItems,
      ...settingsItems,
      ...themeItems,
    ];
    return raw.map((item) => ({
      ...item,
      searchText:
        item.searchText ?? buildSearchText(item.title, item.category, item.subtitle, item.keywords),
    }));
  });

  const hostItems = $derived(
    connections.map((conn): CommandItem => {
      const subtitle = `${conn.user}@${conn.host}${conn.port !== 22 ? `:${conn.port}` : ""}`;
      const keywords = conn.tags.join(" ");
      return {
        id: `host-${conn.id}`,
        title: conn.name,
        subtitle,
        mono: true,
        keywords,
        searchText: buildSearchText(conn.name, "Hosts", subtitle, keywords),
        connection: conn,
        category: "Hosts",
        icon: Server,
        badge: conn.use_kerberos ? "krb5" : undefined,
        action: () => run(() => onConnectHost(conn)),
      };
    }),
  );

  const suggestedItems = $derived(
    suggestions.map((pred): CommandItem => {
      const subtitle = predictionReason(pred);
      return {
        id: `suggested-${pred.connection.id}`,
        title: pred.connection.name,
        subtitle,
        searchText: buildSearchText(pred.connection.name, "Suggested", subtitle),
        connection: pred.connection,
        category: "Suggested",
        icon: Server,
        badge: pred.connection.use_kerberos ? "krb5" : undefined,
        action: () => run(() => onConnectHost(pred.connection)),
      };
    }),
  );

  const groups = $derived.by((): CommandGroup[] => {
    const q = query.trim().toLowerCase();
    const buckets: Record<Category, CommandItem[]> = {
      Suggested: [],
      Hosts: [],
      Snippets: [],
      Actions: [],
      Teams: [],
      Navigation: [],
      Settings: [],
      Themes: [],
    };

    const rankedSnippets = onRunSnippet ? rankSnippets(query, snippetsState.items) : [];
    const snippetLimit = q ? 20 : 5;
    buckets.Snippets = rankedSnippets.slice(0, snippetLimit).map((snippet): CommandItem => {
      const subtitle = snippet.description || snippet.body;
      const keywords = `${snippet.tags.join(" ")} ${snippet.risk} ${snippet.body}`;
      return {
        id: `snippet-${snippet.id}`,
        title: snippet.name,
        subtitle,
        mono: !snippet.description,
        keywords,
        searchText: buildSearchText(snippet.name, "Snippets", subtitle, keywords),
        category: "Snippets",
        icon: BookOpen,
        badge: snippet.risk,
        action: () => run(() => onRunSnippet?.(snippet)),
      };
    });

    if (!q) {
      // Default view: suggested hosts, top-ranked hosts, top snippets, then actions and navigation.
      buckets.Suggested = suggestedItems;
      buckets.Hosts = hostItems.slice(0, 5);
      for (const item of staticItems) {
        if (item.category === "Themes" || item.category === "Settings") continue;
        if (item.category === "Teams" && !item.urgent) continue;
        buckets[item.category].push(item);
      }
    } else {
      for (const item of hostItems) {
        if (item.searchText.includes(q)) {
          buckets.Hosts.push(item);
          if (buckets.Hosts.length >= MAX_HOST_MATCHES) break;
        }
      }
      for (const item of staticItems) {
        if (item.searchText.includes(q)) {
          buckets[item.category].push(item);
        }
      }
    }

    const out: CommandGroup[] = [];
    let start = 0;
    for (const category of CATEGORY_ORDER) {
      const items = buckets[category];
      if (items.length === 0) continue;
      out.push({ category, start, items });
      start += items.length;
    }
    return out;
  });

  const flatItems = $derived(groups.flatMap((g) => g.items));

  /** The host under the highlight (a Hosts or Suggested row), if any. */
  const highlightedHost = $derived.by((): Connection | null => {
    const item = flatItems[Math.min(selectedIndex, flatItems.length - 1)];
    return item?.connection ?? null;
  });

  const ALT = IS_MAC ? "⌥" : "Alt";
  const CONNECT_CLI = shortcut(HOST_SHORTCUTS, "host-connect")?.cli ?? "bssh connect <host>";

  interface HostVerb {
    id: string;
    label: string;
    title: string;
    icon: typeof Server;
    keys: string[];
    cli?: string;
    run: (conn: Connection) => void;
  }

  const HOST_VERBS: HostVerb[] = [
    {
      id: "host-connect-tab",
      label: "New tab",
      title: "Connect in new tab",
      icon: TerminalSquare,
      keys: ["Shift", "↵"],
      run: (c) => onConnectHost(c, { newTab: true }),
    },
    {
      id: "host-files",
      label: "Browse files",
      title: "Browse files",
      icon: FolderOpen,
      keys: [MOD, "↵"],
      run: (c) => {
        requestFilesHost(c.id);
        onSelectTab("sftp");
      },
    },
    {
      id: "host-copy",
      label: "Copy",
      title: "Copy ssh command",
      icon: Copy,
      keys: [ALT, "C"],
      run: (c) => onCopyCommand(toSshCommand(c), c.id),
    },
    {
      id: "host-edit",
      label: "Edit",
      title: "Edit host",
      icon: Pencil,
      keys: [ALT, "E"],
      cli: shortcut(HOST_SHORTCUTS, "host-edit")?.cli,
      run: (c) => onEditHost(c),
    },
    {
      id: "host-why",
      label: "Why this rank?",
      title: "Explain why this host is ranked here",
      icon: BarChart3,
      keys: [ALT, "W"],
      cli: "bssh why <host>",
      run: (c) => onExplainRank?.(c, query.trim() || undefined),
    },
  ];

  const visibleVerbs = $derived(
    HOST_VERBS.filter(
      (v) =>
        (v.id !== "host-files" || viewEnabled("sftp", settings)) &&
        (v.id !== "host-why" || Boolean(onExplainRank)),
    ),
  );
  let hoveredVerb = $state<string | null>(null);
  const verbCli = $derived.by(() => {
    if (!highlightedHost) return null;
    const verb = hoveredVerb ? visibleVerbs.find((v) => v.id === hoveredVerb) : null;
    const template = verb?.cli ?? CONNECT_CLI;
    return template.replace("<host>", highlightedHost.name);
  });

  function runVerb(verb: HostVerb) {
    const host = highlightedHost;
    if (!host) return;
    run(() => verb.run(host));
  }

  const FOCUSABLE_SELECTOR = [
    "a[href]",
    'button:not([disabled]):not([tabindex="-1"])',
    "input:not([disabled])",
    "select:not([disabled])",
    "textarea:not([disabled])",
    '[tabindex]:not([tabindex="-1"])',
  ].join(", ");

  function getFocusableElements(): HTMLElement[] {
    if (!dialogElement) return [];
    return Array.from(dialogElement.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR)).filter(
      (el) => el.offsetParent !== null || el === document.activeElement,
    );
  }

  let previousFocus: HTMLElement | null = null;

  $effect(() => {
    if (!open) return;
    previousFocus = document.activeElement as HTMLElement | null;
    query = "";
    selectedIndex = 0;
    hoveredVerb = null;
    let cancelled = false;
    untrack(() => {
      void loadWorkspaces();
      void loadSnippets().catch(() => {});
    });
    invoke<Prediction[]>("predict_connections", { limit: 3 })
      .then((list) => {
        if (!cancelled) {
          suggestions = list.filter((p) => p.breakdown.total_w > 0 || Boolean(p.connection.last_used));
        }
      })
      .catch(() => {
        if (!cancelled) suggestions = [];
      });
    teamsInfo = null;
    invoke<TeamsStatus>("teams_status")
      .then(async (status) => {
        if (cancelled) return;
        const identity = Boolean(status?.identity);
        const unlocked = Boolean(status?.unlocked);
        let attention: TeamAttention[] = [];
        if (unlocked) attention = (await invoke<TeamAttention[] | null>("teams_attention").catch(() => null)) ?? [];
        if (cancelled) return;
        teamsInfo = {
          identity,
          unlocked,
          teams: (status?.teams ?? []).map((t) => {
            const a = attention.find((x) => x.team_id === t.team_id);
            return { id: t.team_id, name: t.name, admin: a?.role === "admin", pending: a?.pending_devices ?? 0 };
          }),
        };
      })
      .catch(() => {
        if (!cancelled) teamsInfo = null;
      });

    function handleWindowKeydown(e: KeyboardEvent) {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        onClose();
        return;
      }
      if (e.key !== "Tab") return;
      const focusables = getFocusableElements();
      if (focusables.length === 0) {
        e.preventDefault();
        dialogElement?.focus();
        return;
      }
      const active = document.activeElement as HTMLElement | null;
      const first = focusables[0];
      const last = focusables[focusables.length - 1];
      if (e.shiftKey && (active === first || !dialogElement?.contains(active))) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && (active === last || !dialogElement?.contains(active))) {
        e.preventDefault();
        first.focus();
      }
    }

    window.addEventListener("keydown", handleWindowKeydown);
    const raf = requestAnimationFrame(() => inputElement?.focus());
    return () => {
      cancelled = true;
      window.removeEventListener("keydown", handleWindowKeydown);
      cancelAnimationFrame(raf);
      if (previousFocus?.isConnected) previousFocus.focus({ preventScroll: true });
    };
  });

  async function select(index: number) {
    selectedIndex = index;
    await tick();
    listElement
      ?.querySelector<HTMLElement>(`[data-index="${index}"]`)
      ?.scrollIntoView({ block: "nearest" });
  }

  function handleKeydown(e: KeyboardEvent) {
    const count = flatItems.length;
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onClose();
    } else if (e.key === "ArrowDown" && count > 0) {
      e.preventDefault();
      void select((selectedIndex + 1) % count);
    } else if (e.key === "ArrowUp" && count > 0) {
      e.preventDefault();
      void select((selectedIndex - 1 + count) % count);
    } else if (
      highlightedHost &&
      e.altKey &&
      !e.ctrlKey &&
      !e.metaKey &&
      !e.shiftKey &&
      (e.code === "KeyC" || e.key.toLowerCase() === "c")
    ) {
      e.preventDefault();
      const verb = HOST_VERBS.find((v) => v.id === "host-copy");
      if (verb) runVerb(verb);
    } else if (
      highlightedHost &&
      e.altKey &&
      !e.ctrlKey &&
      !e.metaKey &&
      !e.shiftKey &&
      (e.code === "KeyE" || e.key.toLowerCase() === "e")
    ) {
      e.preventDefault();
      const verb = HOST_VERBS.find((v) => v.id === "host-edit");
      if (verb) runVerb(verb);
    } else if (
      highlightedHost &&
      e.altKey &&
      !e.ctrlKey &&
      !e.metaKey &&
      !e.shiftKey &&
      (e.code === "KeyW" || e.key.toLowerCase() === "w")
    ) {
      e.preventDefault();
      const verb = HOST_VERBS.find((v) => v.id === "host-why");
      if (verb) runVerb(verb);
    } else if (e.key === "Enter") {
      e.preventDefault();
      const combo = (id: string) => {
        const k = keysOf(HOST_SHORTCUTS, id) ?? [];
        return k.includes("Shift") ? e.shiftKey : k.includes(MOD) ? e.ctrlKey || e.metaKey : false;
      };
      if (highlightedHost && combo("host-connect-tab")) {
        runVerb(HOST_VERBS.find((v) => v.id === "host-connect-tab")!);
      } else if (highlightedHost && combo("host-files") && viewEnabled("sftp", settings)) {
        runVerb(HOST_VERBS.find((v) => v.id === "host-files")!);
      } else {
        flatItems[Math.min(selectedIndex, count - 1)]?.action();
      }
    }
  }
</script>

{#if open}
  <div
    class="fixed inset-0 z-[200] flex items-start justify-center bg-overlay px-4 pt-[15vh]"
    style="animation: fade-in 120ms ease-out"
    role="presentation"
    onpointerdown={(e) => {
      if (e.target === e.currentTarget) onClose();
    }}
  >
    <div
      bind:this={dialogElement}
      class="flex max-h-[min(560px,72vh)] w-full max-w-[640px] flex-col overflow-hidden rounded-xl border border-border-hover bg-surface-raised shadow-xl outline-none"
      style="animation: popover-enter 140ms var(--ease-out)"
      role="dialog"
      aria-modal="true"
      aria-label="Command palette"
      tabindex="-1"
      onkeydown={handleKeydown}
    >
      <div class="flex h-13 shrink-0 items-center gap-3 border-b border-border px-4 focus-within:border-border-focus focus-within:ring-2 focus-within:ring-inset focus-within:ring-border-focus/40">
        <Search size={16} class="shrink-0 text-muted" aria-hidden="true" />
        <input
          bind:this={inputElement}
          type="text"
          bind:value={query}
          oninput={() => (selectedIndex = 0)}
          placeholder="Search hosts, actions and views"
          aria-label="Search commands"
          role="combobox"
          aria-autocomplete="list"
          aria-expanded="true"
          aria-controls="command-palette-list"
          aria-activedescendant={flatItems[selectedIndex] ? `cmd-${flatItems[selectedIndex].id}` : undefined}
          autocomplete="off"
          spellcheck="false"
          class="h-full min-w-0 flex-1 border-none bg-transparent text-base text-primary outline-none placeholder:text-muted"
        />
        {#if query}
          <button
            type="button"
            class="btn-icon btn-icon-sm"
            aria-label="Clear search"
            onclick={() => {
              query = "";
              selectedIndex = 0;
              inputElement?.focus();
            }}
          >
            <X size={14} />
          </button>
        {/if}
      </div>

      <div
        bind:this={listElement}
        id="command-palette-list"
        class="min-h-0 flex-1 overflow-y-auto p-1.5"
        role="listbox"
        aria-label="Commands"
      >
        {#each groups as group (group.category)}
          <div role="group" aria-label={group.category} class="pb-1">
            <div class="section-label px-2 pb-1 pt-2">{group.category}</div>
            {#each group.items as item, i (item.id)}
              {@const index = group.start + i}
              {@const active = index === selectedIndex}
              <button
                type="button"
                id="cmd-{item.id}"
                data-index={index}
                role="option"
                aria-selected={active}
                tabindex="-1"
                class="flex h-9 w-full cursor-pointer items-center gap-2.5 rounded-md px-2 text-left text-sm transition-colors duration-fast {active
                  ? 'bg-surface-active text-primary'
                  : 'text-secondary'}"
                onmousemove={() => {
                  if (selectedIndex !== index) selectedIndex = index;
                }}
                onclick={item.action}
              >
                <item.icon size={14} class="shrink-0 {active ? 'text-primary' : 'text-muted'}" />
                <span class="shrink-0 truncate {active ? 'text-primary' : 'text-primary/90'}">{item.title}</span>
                {#if item.subtitle}
                  <span class="min-w-0 truncate text-xs text-muted {item.mono ? 'font-mono' : ''}">{item.subtitle}</span>
                {/if}
                <span class="ml-auto flex shrink-0 items-center gap-1.5 pl-2">
                  {#if item.badge}
                    <span class="badge badge-neutral">{item.badge}</span>
                  {/if}
                  {#if (item.category === "Hosts" || item.category === "Suggested") && active}
                    <span class="text-xs text-muted">Connect</span>
                    <kbd class="kbd">↵</kbd>
                  {:else if item.keys}
                    {#each item.keys as key (key)}
                      <kbd class="kbd">{key}</kbd>
                    {/each}
                  {/if}
                </span>
              </button>
            {/each}
          </div>
        {:else}
          <div class="flex flex-col items-center gap-1 px-6 py-10 text-center">
            <p class="m-0 text-sm font-medium text-primary">No results for “{query.trim()}”</p>
            <p class="m-0 text-xs text-muted">Try a host name, address, tag or action.</p>
          </div>
        {/each}
      </div>

      <div class="sr-only" aria-live="polite" aria-atomic="true">
        {flatItems.length} {flatItems.length === 1 ? "result" : "results"}
      </div>

      <div class="flex h-10 shrink-0 items-center gap-3 border-t border-border px-3 text-xs text-muted">
        {#if highlightedHost}
          <div
            class="flex min-w-0 flex-1 items-center gap-1 overflow-hidden"
            role="group"
            aria-label="Actions for {highlightedHost.name}"
          >
            {#each visibleVerbs as verb (verb.id)}
              <button
                type="button"
                class="inline-flex h-7 shrink-0 cursor-pointer items-center gap-1 rounded px-1.5 text-xs text-secondary transition-colors duration-fast hover:bg-hover-on-floating hover:text-primary"
                title={verb.title}
                onclick={() => runVerb(verb)}
                onmouseenter={() => (hoveredVerb = verb.id)}
                onfocus={() => (hoveredVerb = verb.id)}
                onmouseleave={() => (hoveredVerb = null)}
                onblur={() => (hoveredVerb = null)}
              >
                <verb.icon size={12} class="shrink-0" />
                <span>{verb.label}</span>
                {#if verb.keys.length > 0}
                  <span class="flex items-center gap-0.5">
                    {#each verb.keys as key (key)}<kbd class="kbd">{key}</kbd>{/each}
                  </span>
                {/if}
              </button>
            {/each}
            {#if verbCli}
              <span class="ml-auto min-w-0 truncate pl-2 font-mono text-2xs text-muted" title={verbCli}>{verbCli}</span>
            {/if}
          </div>
        {:else}
          <span class="flex items-center gap-1.5">
            <kbd class="kbd">↑</kbd><kbd class="kbd">↓</kbd> Navigate
          </span>
          <span class="flex items-center gap-1.5"><kbd class="kbd">↵</kbd> Open</span>
          <span class="flex items-center gap-1.5"><kbd class="kbd">esc</kbd> Close</span>
          <span class="ml-auto tabular-nums">{flatItems.length} {flatItems.length === 1 ? "result" : "results"}</span>
        {/if}
      </div>
    </div>
  </div>
{/if}
