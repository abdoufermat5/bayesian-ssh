import AxeBuilder from "@axe-core/playwright";
import { test, expect, type Page } from "./fixtures/app";

const drawer = (page: Page) => page.getByTestId("snippets-drawer");

async function openDrawerFromConsole(page: Page) {
  await page.locator(".view-header").getByRole("button", { name: "Snippets" }).click();
  await expect(drawer(page)).toBeVisible();
}

test.describe("snippets & runbooks", () => {
  test("creates a parameterized snippet in the Console drawer with risk badge", async ({ app, page }) => {
    await app.gotoApp();
    await openDrawerFromConsole(page);

    // Seeded snippets load and show risk badges.
    await expect(drawer(page).getByText("tail-service-logs")).toBeVisible();
    await expect(drawer(page).getByText("restart-service")).toBeVisible();
    await expect(drawer(page).getByText("purge-cache-dir")).toBeVisible();

    // Create a new mutating snippet with {{param}} placeholders.
    await drawer(page).getByRole("button", { name: "New snippet" }).click();
    await drawer(page).getByLabel("Name", { exact: true }).fill("drain-k8s-node");
    await drawer(page).getByLabel("Description").fill("Cordon and drain a node safely");
    await drawer(page).getByLabel("Risk level").selectOption("mutating");
    await drawer(page).getByLabel("Tags").fill("k8s, maintenance");
    await drawer(page)
      .getByLabel("Command template")
      .fill("kubectl drain {{node}} --ignore-daemonsets");
    await drawer(page).getByRole("button", { name: /Detect/ }).click();

    await expect(drawer(page).getByLabel("Parameter 1 name")).toHaveValue("node");
    await app.clearIpc();
    await drawer(page).getByRole("button", { name: "Save snippet" }).click();

    await app.waitForIpc("save_snippet", 1);
    const savedCard = drawer(page).locator("article").filter({ hasText: "drain-k8s-node" });
    await expect(savedCard).toBeVisible();
    await expect(savedCard.locator(".badge-warning")).toHaveText("mutating");

    // Search filters to the newly created snippet.
    await drawer(page).getByLabel("Search snippets").fill("drain-k8s");
    await expect(drawer(page).locator("article")).toHaveCount(1);
    await expect(savedCard).toBeVisible();
  });

  test("previews parameterized command with POSIX single-quoting safety and choice select", async ({
    app,
    page,
  }) => {
    await app.gotoApp();
    await openDrawerFromConsole(page);

    // Launch "tail-service-logs" (readonly, choices for lines, free text for service) on fleet.
    const card = drawer(page).locator("article").filter({ hasText: "tail-service-logs" });
    await card.getByRole("button", { name: "Run on fleet" }).click();

    const modal = page.getByRole("dialog", { name: "Run snippet: tail-service-logs" });
    await expect(modal).toBeVisible();

    // Missing required parameter surfaces validation error and disables submission.
    await expect(modal.getByRole("alert")).toContainText("Missing required parameter");
    const submitBtn = modal.getByRole("button", { name: /Open in batch run/ });
    await expect(submitBtn).toBeDisabled();

    // Supply a shell-injection payload and verify strict POSIX single-quoting in live preview.
    await modal.getByLabel("service").fill("nginx; rm -rf / && it's");
    await modal.getByLabel("lines").selectOption("500");

    const preview = modal.getByTestId("snippet-rendered-preview");
    await expect(preview).toContainText(
      "journalctl -u 'nginx; rm -rf / && it'\\''s' -n '500' --no-pager",
    );
    await expect(submitBtn).toBeEnabled();

    // Readonly snippet does not require an alertdialog confirmation gate.
    await app.clearIpc();
    await submitBtn.click();
    await expect(page.getByRole("alertdialog")).toHaveCount(0);
    await app.waitForIpc("record_snippet_use", 1);

    // Batch Exec modal opens pre-populated with the quoted command.
    const batchDialog = page.getByRole("dialog", { name: "Run command on hosts" });
    await expect(batchDialog).toBeVisible();
    await expect(page.locator("#exec-command-input")).toHaveValue(
      "journalctl -u 'nginx; rm -rf / && it'\\''s' -n '500' --no-pager",
    );
  });

  test("flags raw: true parameters and enforces role=alertdialog confirmation for destructive snippets", async ({
    app,
    page,
  }) => {
    await app.gotoApp();
    await openDrawerFromConsole(page);

    const card = drawer(page).locator("article").filter({ hasText: "purge-cache-dir" });
    await card.getByRole("button", { name: "Run on fleet" }).click();

    const modal = page.getByRole("dialog", { name: "Run snippet: purge-cache-dir" });
    await expect(modal).toBeVisible();
    await expect(modal.getByText("raw: true")).toBeVisible();

    await modal.getByLabel("subdir").fill("nginx-cache; id");
    await modal.getByLabel("extra_flags").fill("-v --one-file-system");

    const preview = modal.getByTestId("snippet-rendered-preview");
    await expect(preview).toContainText(
      "sudo rm -rf /var/cache/'nginx-cache; id' -v --one-file-system",
    );
    await expect(modal.getByRole("status")).toContainText("Raw unquoted parameters:");
    await expect(modal.getByRole("status")).toContainText("extra_flags");

    // Clicking the primary button must open an accessible alertdialog first (no use recorded yet).
    await app.clearIpc();
    await modal.getByRole("button", { name: /Open in batch run/ }).click();

    const alertDialog = page.getByRole("alertdialog", {
      name: "Confirm destructive snippet: purge-cache-dir",
    });
    await expect(alertDialog).toBeVisible();
    await expect(alertDialog).toContainText("sudo rm -rf /var/cache/'nginx-cache; id' -v --one-file-system");
    expect(await app.ipcCalls("record_snippet_use")).toHaveLength(0);

    // Verify no serious/critical WCAG violations while the alertdialog is open.
    const axe = await new AxeBuilder({ page })
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"])
      .analyze();
    const serious = axe.violations.filter((v) => v.impact === "serious" || v.impact === "critical");
    expect(serious, JSON.stringify(serious)).toEqual([]);

    // Confirming records usage and hands rendered command to Batch Exec.
    await alertDialog.getByRole("button", { name: "Confirm and continue" }).click();
    await app.waitForIpc("record_snippet_use", 1);
    await expect(page.getByRole("dialog", { name: "Run command on hosts" })).toBeVisible();
    await expect(page.locator("#exec-command-input")).toHaveValue(
      "sudo rm -rf /var/cache/'nginx-cache; id' -v --one-file-system",
    );
  });

  test("inserts mutating snippets into active terminal without trailing newline", async ({
    app,
    page,
  }) => {
    await app.gotoApp();

    // Open a terminal session to prod-api-01.
    const row = page.locator("tbody tr", { hasText: "prod-api-01" });
    await row.getByRole("button", { name: /Connect/ }).click();
    await app.waitForIpc("spawn_pty", 1);

    // Open Snippets drawer from the terminal toolbar.
    await page.getByRole("button", { name: "Toggle snippets drawer" }).click();
    await expect(drawer(page)).toBeVisible();

    const card = drawer(page).locator("article").filter({ hasText: "restart-service" });
    await card.getByRole("button", { name: "Insert into terminal" }).click();

    const modal = page.getByRole("dialog", { name: "Run snippet: restart-service" });
    await expect(modal).toBeVisible();
    await expect(modal.getByText(/Inserts without a trailing newline/)).toBeVisible();

    await modal.getByLabel("action").selectOption("restart");
    await modal.getByLabel("service").fill("nginx");
    await expect(modal.getByTestId("snippet-rendered-preview")).toContainText(
      "sudo systemctl 'restart' 'nginx'",
    );

    await app.clearIpc();
    await modal.getByRole("button", { name: "Insert into terminal" }).click();
    await app.waitForIpc("write_pty", 1);

    const writes = (await app.ipcCalls("write_pty")) as Array<{ sessionId: string; data: string }>;
    expect(writes).toHaveLength(1);
    expect(writes[0].data).toBe("sudo systemctl 'restart' 'nginx'");
    expect(writes[0].data.endsWith("\n")).toBe(false);
    expect(writes[0].data.endsWith("\r")).toBe(false);
  });

  test("integrates snippet picker in BatchExecModal and CommandPalette without expanding sidebar", async ({
    app,
    page,
  }) => {
    await app.gotoApp();

    // Sidebar stays strictly at 8 view items (7 nav items + Settings).
    await expect(page.locator(".sidebar nav button")).toHaveCount(7);
    await expect(page.locator(".sidebar").getByRole("button", { name: /^Settings/ })).toHaveCount(1);

    // BatchExecModal snippet picker: selecting a mutating snippet across 8 hosts requires confirmation.
    await page.locator(".view-header").getByRole("button", { name: "Batch run" }).click();
    const batchDialog = page.getByRole("dialog", { name: "Run command on hosts" });
    await expect(batchDialog).toBeVisible();

    await batchDialog.getByRole("button", { name: "Pick snippet" }).click();
    await batchDialog.getByRole("button", { name: /restart-service/ }).click();

    const runModal = page.getByRole("dialog", { name: "Run snippet: restart-service" });
    await runModal.getByLabel("service").fill("api-worker");
    await runModal.getByRole("button", { name: "Use in batch run" }).click();

    const confirmAlert = page.getByRole("alertdialog", {
      name: "Confirm snippet execution: restart-service",
    });
    await expect(confirmAlert).toBeVisible();
    await confirmAlert.getByRole("button", { name: "Confirm and continue" }).click();
    await expect(page.locator("#exec-command-input")).toHaveValue(
      "sudo systemctl 'reload' 'api-worker'",
    );
    await page.keyboard.press("Escape");

    // CommandPalette exposes snippets under the Snippets group.
    await app.openPalette();
    const palette = page.getByRole("dialog", { name: "Command palette" });
    await palette.getByRole("combobox", { name: "Search commands" }).fill("tail-service-logs");
    await expect(palette.getByRole("option", { name: /tail-service-logs/ })).toBeVisible();
    await page.keyboard.press("Enter");
    await expect(page.getByRole("dialog", { name: "Run snippet: tail-service-logs" })).toBeVisible();
  });
});
