import AxeBuilder from "@axe-core/playwright";
import { test, expect } from "./fixtures/app";

test.describe("managed tunnels drawer", () => {
  test("opens from Console and keeps sidebar strictly at 8 nav views", async ({ app, page }) => {
    await app.gotoApp();

    // Sidebar keeps strictly 7 nav buttons + Settings = 8 top-level views (no Tunnels sidebar tab).
    await expect(page.locator(".sidebar nav button")).toHaveCount(7);
    await expect(page.locator('.sidebar [aria-label="Tunnels"]')).toHaveCount(0);

    await page.getByRole("button", { name: /^Tunnels/ }).click();
    const drawer = page.getByRole("complementary", { name: "Managed tunnels" });
    await expect(drawer).toBeVisible();
    await expect(drawer.getByText("pg-prod")).toBeVisible();
    await expect(drawer.getByText("corp-socks")).toBeVisible();
    await expect(drawer.getByText("lan-web")).toBeVisible();
    await expect(drawer.getByText("webhook-dev")).toBeVisible();

    // Workspace still has exactly one h1 ("Hosts").
    await expect(page.locator(".workspace h1")).toHaveCount(1);
  });

  test("starts/stops loopback tunnel and copies local + SOCKS5 endpoints", async ({ app, page }) => {
    await app.gotoApp();
    await page.getByRole("button", { name: /^Tunnels/ }).click();
    const drawer = page.getByRole("complementary", { name: "Managed tunnels" });
    await expect(drawer).toBeVisible();

    // Loopback local tunnel starts immediately without exposure alertdialog.
    await drawer.getByRole("button", { name: "Start tunnel pg-prod" }).click();
    await expect(page.getByRole("alertdialog")).toHaveCount(0);
    await app.waitForIpc("start_tunnel");
    expect(await app.ipcCalls("start_tunnel")).toEqual([{ id: "tun-pg-prod" }]);
    await expect(drawer.getByRole("button", { name: "Stop tunnel pg-prod" })).toBeVisible();

    // Copy local endpoint (127.0.0.1:15432) and dynamic SOCKS5 endpoint (socks5://127.0.0.1:1080).
    await drawer.getByRole("button", { name: "Copy endpoint 127.0.0.1:15432" }).click();
    await drawer.getByRole("button", { name: "Copy endpoint socks5://127.0.0.1:1080" }).click();
    await app.waitForIpc("write_clipboard_text", 2);
    expect(await app.ipcCalls("write_clipboard_text")).toEqual([
      { text: "127.0.0.1:15432" },
      { text: "socks5://127.0.0.1:1080" },
    ]);

    // Stop active tunnel.
    await drawer.getByRole("button", { name: "Stop tunnel pg-prod" }).click();
    await app.waitForIpc("stop_tunnel");
    expect(await app.ipcCalls("stop_tunnel")).toEqual([{ id: "tun-pg-prod" }]);
    await expect(drawer.getByRole("button", { name: "Start tunnel pg-prod" })).toBeVisible();
  });

  test("requires explicit alertdialog confirmation for non-loopback (0.0.0.0) and remote (-R) tunnels", async ({
    app,
    page,
  }) => {
    await app.gotoApp();
    await page.getByRole("button", { name: /^Tunnels/ }).click();
    const drawer = page.getByRole("complementary", { name: "Managed tunnels" });
    await expect(drawer).toBeVisible();

    // Non-loopback 0.0.0.0 tunnel opens confirmation alertdialog; Cancel prevents start_tunnel.
    await drawer.getByRole("button", { name: "Start tunnel lan-web" }).click();
    const alertDialog = page.getByRole("alertdialog", { name: "Confirm network-exposed tunnel" });
    await expect(alertDialog).toBeVisible();
    await expect(alertDialog).toContainText("0.0.0.0");
    await alertDialog.getByRole("button", { name: "Cancel", exact: true }).click();
    await expect(alertDialog).toBeHidden();
    expect(await app.ipcCalls("start_tunnel")).toHaveLength(0);

    // Remote (-R) tunnel opens confirmation alertdialog; confirming starts it.
    await drawer.getByRole("button", { name: "Start tunnel webhook-dev" }).click();
    await expect(alertDialog).toBeVisible();
    await expect(alertDialog).toContainText("Remote forwarding");
    await alertDialog.getByRole("button", { name: "Start exposed tunnel" }).click();
    await expect(alertDialog).toBeHidden();
    await app.waitForIpc("start_tunnel");
    expect(await app.ipcCalls("start_tunnel")).toEqual([{ id: "tun-webhook-dev" }]);
    await expect(drawer.getByRole("button", { name: "Stop tunnel webhook-dev" })).toBeVisible();
  });

  test("creates and deletes a saved tunnel and reacts to live tunnel-status events", async ({
    app,
    page,
  }) => {
    await app.gotoApp();
    await page.getByRole("button", { name: /^Tunnels/ }).click();
    const drawer = page.getByRole("complementary", { name: "Managed tunnels" });
    await expect(drawer).toBeVisible();

    // Create a new local tunnel via form.
    await drawer.getByRole("button", { name: "New tunnel" }).click();
    await drawer.getByLabel("Name").fill("redis-local");
    await drawer.getByLabel("Port", { exact: true }).fill("16379");
    await drawer.getByLabel("Target port").fill("6379");
    await drawer.getByRole("button", { name: "Save tunnel" }).click();

    await app.waitForIpc("save_tunnel");
    await expect(drawer.getByText("redis-local")).toBeVisible();

    // Live backend event transitions pg-prod to reconnecting and failed.
    await app.mockEmit("tunnel-status", {
      tunnel_id: "tun-pg-prod",
      state: {
        state: "reconnecting",
        attempt: 2,
        next_retry_ms: 4000,
        last_error: "connection reset",
      },
    });
    await expect(
      drawer.getByRole("status").filter({ hasText: /Reconnecting \(attempt 2, retry in 4s\)/ }),
    ).toBeVisible();

    await app.mockEmit("tunnel-status", {
      tunnel_id: "tun-pg-prod",
      state: {
        state: "failed",
        reason: "EADDRINUSE: port 15432 already bound",
        permanent: true,
      },
    });
    await expect(
      drawer.getByRole("alert").filter({ hasText: "EADDRINUSE: port 15432 already bound" }),
    ).toBeVisible();

    // Delete newly created tunnel.
    await drawer.getByRole("button", { name: "Delete tunnel redis-local" }).click();
    await app.waitForIpc("delete_tunnel");
    await expect(drawer.getByText("redis-local")).toHaveCount(0);
  });

  test("opens from Command Palette and TerminalsView strip and passes WCAG 2.1 AA", async ({
    app,
    page,
  }) => {
    await app.gotoApp();

    // Open via Command Palette from another view (Keys).
    await app.nav("Keys");
    await app.openPalette();
    const palette = page.getByRole("dialog", { name: "Command palette" });
    await palette.getByRole("combobox").fill("Manage tunnels");
    await palette.getByRole("option", { name: /Manage tunnels/ }).click();

    const drawer = page.getByRole("complementary", { name: "Managed tunnels" });
    await expect(drawer).toBeVisible();

    // Check WCAG 2.1 AA with the drawer open.
    const drawerAxe = await new AxeBuilder({ page })
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"])
      .analyze();
    const drawerSerious = drawerAxe.violations.filter(
      (v) => v.impact === "serious" || v.impact === "critical",
    );
    expect(drawerSerious, JSON.stringify(drawerSerious, null, 2)).toEqual([]);

    // Check WCAG 2.1 AA on the exposure confirmation alertdialog.
    await drawer.getByRole("button", { name: "Start tunnel lan-web" }).click();
    await expect(
      page.getByRole("alertdialog", { name: "Confirm network-exposed tunnel" }),
    ).toBeVisible();
    const dialogAxe = await new AxeBuilder({ page })
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"])
      .analyze();
    const dialogSerious = dialogAxe.violations.filter(
      (v) => v.impact === "serious" || v.impact === "critical",
    );
    expect(dialogSerious, JSON.stringify(dialogSerious, null, 2)).toEqual([]);
    await page.keyboard.press("Escape");

    // Close drawer, open a terminal session, and verify TerminalsView strip trigger reopens it.
    await drawer.getByRole("button", { name: "Close tunnels drawer" }).click();
    await expect(drawer).toBeHidden();

    await page.getByRole("button", { name: /Connect to prod-api-01/ }).click();
    const toggleBtn = page.getByRole("button", { name: "Toggle tunnels drawer" });
    await expect(toggleBtn).toBeVisible();
    await toggleBtn.click();
    await expect(drawer).toBeVisible();
  });
});
