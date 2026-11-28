import { test, expect, type Page } from "./fixtures/app";

const sessionTabs = (page: Page) => page.locator('[role="tab"][data-tab-id]');

async function openSessions(page: Page, hosts: string[]): Promise<string[]> {
  await page.getByRole("button", { name: `Connect to ${hosts[0]}`, exact: true }).click();
  for (const host of hosts.slice(1)) {
    await page.getByRole("button", { name: "New session" }).click();
    await page.getByRole("option", { name: new RegExp(host) }).click();
  }
  const tabs = sessionTabs(page);
  await expect(tabs).toHaveCount(hosts.length);
  const ids: string[] = [];
  for (const host of hosts) {
    ids.push((await tabs.filter({ hasText: host }).getAttribute("data-tab-id")) ?? "");
  }
  return ids;
}

test.describe("console — saved workspaces", () => {
  test("saves current split + group layout with pinned connection_ids and reopens it after reload", async ({
    app,
    page,
  }) => {
    await app.gotoApp();
    await app.nav("Console");

    // Open prod-api-01, split staging-web to the right, and resize the split to 60%.
    const [prodTabId] = await openSessions(page, ["prod-api-01"]);

    await page.getByRole("button", { name: "Split right" }).click();
    await page.getByRole("option", { name: /staging-web/ }).click();

    const divider = page.getByRole("separator", { name: "Resize split" });
    await expect(divider).toBeVisible();
    await divider.focus();
    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("ArrowRight");
    await expect(divider).toHaveAttribute("aria-valuenow", "60");

    // Put prod-api-01 into a named tab group.
    await page.locator(`[data-tab-id="${prodTabId}"]`).click({ button: "right" });
    await page.getByRole("menuitem", { name: "Add to new group" }).click();
    const editor = page.getByRole("dialog", { name: "Edit group" });
    await editor.getByLabel("Group name").fill("oncall");
    await editor.getByRole("radio", { name: "red" }).click();
    await editor.getByLabel("Group name").press("Enter");
    await expect(editor).toBeHidden();

    // Save current layout from HostLauncher.
    await page.getByRole("button", { name: "New session" }).click();
    await page.getByRole("button", { name: "Save current layout…" }).click();

    const saveDialog = page.getByRole("dialog", { name: "Save workspace layout" });
    await expect(saveDialog).toBeVisible();
    await saveDialog.getByLabel("Workspace name").fill("prod-triage");
    await saveDialog.getByLabel(/Description/).fill("API + staging split");
    await saveDialog.getByRole("button", { name: "Save workspace" }).click();
    await expect(saveDialog).toBeHidden();

    // Verify IPC payload uses pinned connection IDs (id-0, id-3), never ephemeral PTY tab IDs.
    const saveCalls = (await app.ipcCalls("save_workspace")) as Array<{
      name: string;
      description: string | null;
      layoutJson: string;
    }>;
    expect(saveCalls).toHaveLength(1);
    expect(saveCalls[0].name).toBe("prod-triage");
    expect(saveCalls[0].description).toBe("API + staging split");

    const savedLayout = JSON.parse(saveCalls[0].layoutJson) as {
      version: number;
      tabs: Array<{ slot: string; connection_id: string; group_index: number | null }>;
      groups: Array<{ name: string; color: string; collapsed: boolean; connection_ids: string[] }>;
      splits: Array<{ kind: string; direction: string; ratio: number }>;
    };
    expect(savedLayout.version).toBe(1);
    expect(savedLayout.tabs.map((t) => t.connection_id)).toEqual(["id-0", "id-3"]);
    expect(saveCalls[0].layoutJson).not.toContain(prodTabId);
    expect(savedLayout.groups).toEqual([
      { name: "oncall", color: "red", collapsed: false, connection_ids: ["id-0"] },
    ]);
    expect(savedLayout.splits).toHaveLength(1);
    expect(savedLayout.splits[0].direction).toBe("row");
    expect(savedLayout.splits[0].ratio).toBeCloseTo(0.6, 2);

    // Reload the app (fresh sessions, zero open tabs) and reopen the workspace via Command Palette.
    await page.reload();
    await expect(page.locator(".app-shell")).toBeVisible({ timeout: 15000 });

    await app.openPalette();
    const palette = page.getByRole("dialog", { name: "Command palette" });
    await palette.getByRole("combobox", { name: "Search commands" }).fill("prod-triage");
    await palette.getByRole("option", { name: /Open workspace: prod-triage/ }).click();
    await expect(palette).toBeHidden();

    // Both panes, the split ratio, and the tab group are restored.
    await expect(sessionTabs(page)).toHaveCount(2);
    await expect(page.getByRole("tabpanel", { name: "prod-api-01" })).toBeVisible();
    await expect(page.getByRole("tabpanel", { name: "staging-web" })).toBeVisible();
    await expect(page.getByRole("separator", { name: "Resize split" })).toHaveAttribute("aria-valuenow", "60");
    await expect(page.getByRole("button", { name: /^oncall, 1 session$/ })).toBeVisible();
  });

  test("reuses already-open sessions and only connects missing hosts when opening a workspace", async ({
    app,
    page,
  }) => {
    await page.addInitScript(() => {
      (window as unknown as { __MOCK_WORKSPACES?: unknown[] }).__MOCK_WORKSPACES = [
        {
          id: "ws-reuse",
          name: "api-pair",
          description: "API primary + secondary",
          layout_json: JSON.stringify({
            version: 1,
            tabs: [
              { slot: "t0", connection_id: "id-0", connection_name: "prod-api-01", group_index: null },
              { slot: "t1", connection_id: "id-1", connection_name: "prod-api-02", group_index: null },
            ],
            groups: [],
            splits: [
              {
                kind: "split",
                direction: "row",
                ratio: 0.5,
                first: { kind: "slot", slot: "t0" },
                second: { kind: "slot", slot: "t1" },
              },
            ],
            active_slot: "t0",
          }),
          created_at: new Date().toISOString(),
          updated_at: new Date().toISOString(),
        },
      ];
    });

    await app.gotoApp();
    await app.nav("Console");

    // Open prod-api-01 first and wait for its initial spawn_pty before clearing IPC logs.
    const [existingTabId] = await openSessions(page, ["prod-api-01"]);
    await app.waitForIpc("spawn_pty");
    await app.clearIpc();

    // Reopen "api-pair" from HostLauncher.
    await page.getByRole("button", { name: "New session" }).click();
    await page.getByRole("button", { name: /Open api-pair/ }).click();

    // Both panes are shown side-by-side, and prod-api-01 kept its exact existing tab without respawning.
    await expect(sessionTabs(page)).toHaveCount(2);
    await expect(page.getByRole("tabpanel", { name: "prod-api-01" })).toBeVisible();
    await expect(page.getByRole("tabpanel", { name: "prod-api-02" })).toBeVisible();
    await expect(page.locator(`[data-tab-id="${existingTabId}"]`)).toBeVisible();

    const spawnCalls = (await app.ipcCalls("spawn_pty")) as Array<{ connectionName: string }>;
    expect(spawnCalls.map((c) => c.connectionName)).toEqual(["prod-api-02"]);
    await expect(page.locator('.toast[role="status"]')).toContainText(/reused 1, connected 1/i);
  });

  test("skips deleted hosts with a non-blocking warning toast instead of failing", async ({
    app,
    page,
  }) => {
    await page.addInitScript(() => {
      (window as unknown as { __MOCK_WORKSPACES?: unknown[] }).__MOCK_WORKSPACES = [
        {
          id: "ws-deleted",
          name: "legacy-ops",
          description: "Includes a retired host",
          layout_json: JSON.stringify({
            version: 1,
            tabs: [
              { slot: "t0", connection_id: "id-0", connection_name: "prod-api-01", group_index: null },
              { slot: "t1", connection_id: "deleted-host-999", connection_name: "retired-db", group_index: null },
            ],
            groups: [],
            splits: [
              {
                kind: "split",
                direction: "row",
                ratio: 0.5,
                first: { kind: "slot", slot: "t0" },
                second: { kind: "slot", slot: "t1" },
              },
            ],
            active_slot: "t0",
          }),
          created_at: new Date().toISOString(),
          updated_at: new Date().toISOString(),
        },
      ];
    });

    await app.gotoApp();
    await app.openPalette();
    const palette = page.getByRole("dialog", { name: "Command palette" });
    await palette.getByRole("combobox", { name: "Search commands" }).fill("legacy-ops");
    await palette.getByRole("option", { name: /Open workspace: legacy-ops/ }).click();

    // Surviving host opens cleanly as a single pane (split collapses cleanly), and warning toast appears.
    await expect(sessionTabs(page)).toHaveCount(1);
    await expect(page.getByRole("tabpanel", { name: "prod-api-01" })).toBeVisible();
    await expect(page.getByRole("separator", { name: "Resize split" })).toHaveCount(0);
    await expect(page.locator('.toast[role="status"]')).toContainText(/skipped 1 missing host.*retired-db/i);

    // Deleting the workspace from HostLauncher invokes delete_workspace and removes it from the list.
    await page.getByRole("button", { name: "New session" }).click();
    await page.getByRole("button", { name: "Delete workspace legacy-ops" }).click();
    await app.waitForIpc("delete_workspace");
    await expect(page.getByRole("button", { name: /Open legacy-ops/ })).toHaveCount(0);
  });
});
