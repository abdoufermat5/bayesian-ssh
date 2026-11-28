import { test, expect, type AppFixture, type Page } from "./fixtures/app";
import type { AiHandoff, AiRun } from "../src/lib/types";

const RUN_ID = "run-handoff-0000-4000-8000-000000000001";
const NOW = Date.now();
const iso = (minutesAgo: number) => new Date(NOW - minutesAgo * 60_000).toISOString();

const liveRun: AiRun = {
  run_id: RUN_ID,
  client: "Claude Code 2.0",
  policy: "default",
  started_at: iso(5),
  on_behalf_of: "alice",
  calls: 4,
  denied: 0,
  pending: [],
  grants: [],
  connected: true,
  ended: null,
  paused: false,
};

const sampleHandoff: AiHandoff = {
  id: "handoff-1",
  run_id: RUN_ID,
  agent: "Claude Code 2.0",
  host: "prod-api-01",
  cwd: "/var/log/nginx",
  summary: "Upstream worker pool saturated; interactive inspection needed.",
  suggested_command: "tail -n 50 /var/log/nginx/error.log\necho should-not-run",
  created_at: iso(1),
};

async function seed(
  page: Page,
  data: { runs?: AiRun[]; handoffs?: AiHandoff[]; settings?: unknown },
) {
  await page.addInitScript((d) => {
    const w = window as unknown as Record<string, unknown>;
    if (d.runs) w.__MOCK_AI_RUNS = d.runs;
    if (d.handoffs) w.__MOCK_AI_HANDOFFS = d.handoffs;
    if (d.settings) w.__MOCK_AI_SETTINGS = d.settings;
  }, data);
}

async function emit(page: Page, name: string, payload: unknown) {
  await expect
    .poll(() =>
      page.evaluate(
        (n) =>
          (window as unknown as { __IPC_CALLS(c: string): { event?: string }[] })
            .__IPC_CALLS("plugin:event|listen")
            .some((a) => a?.event === n),
        name,
      ),
    )
    .toBe(true);
  await page.evaluate(
    ([n, p]) =>
      (window as unknown as { __MOCK_EMIT(e: string, p: unknown): void }).__MOCK_EMIT(
        n as string,
        p,
      ),
    [name, payload],
  );
}

async function openAiSettings(app: AppFixture, page: Page) {
  await app.gotoApp();
  await app.nav("Settings");
  await page.getByRole("navigation", { name: "Settings sections" }).getByRole("button", { name: "AI agents" }).click();
  await expect(page.getByRole("heading", { name: "Policies", level: 2 })).toBeVisible();
}

test.describe("AI agent handoff takeover flow", () => {
  test("surfaces handoff in AttentionBanner and AiView, takes over in Console without auto-execution", async ({
    app,
    page,
  }) => {
    await seed(page, { runs: [liveRun] });
    await app.gotoApp();

    // Push a live ai-handoff event from the backend hub.
    await emit(page, "ai-handoff", sampleHandoff);

    // 1. Urgent notice appears in AttentionBanner.
    const attention = page.getByRole("region", { name: "Needs attention" });
    await expect(attention).toBeVisible();
    await expect(attention).toContainText("Claude Code 2.0 requested handoff on prod-api-01");
    await expect(attention).toContainText(sampleHandoff.summary);
    await expect(attention.getByRole("button", { name: "Take over in Console" })).toBeVisible();

    // 2. Card also appears in AI agents view.
    await app.nav("AI agents");
    const handoffsRegion = page.getByRole("region", { name: "Agent handoffs" });
    await expect(handoffsRegion).toBeVisible();
    await expect(handoffsRegion).toContainText("prod-api-01");
    await expect(handoffsRegion).toContainText("/var/log/nginx");
    await expect(handoffsRegion).toContainText(sampleHandoff.summary);

    // 3. Click "Take over in Console" from AiView.
    await handoffsRegion.getByRole("button", { name: "Take over in Console" }).click();

    // Dismisses the handoff notification in the backend and clears AttentionBanner.
    await app.waitForIpc("ai_dismiss_handoff");
    expect(await app.ipcCalls("ai_dismiss_handoff")).toEqual([{ id: "handoff-1" }]);
    await expect(attention).toHaveCount(0);

    // Opens a Console terminal tab for prod-api-01.
    await app.waitForIpc("spawn_pty");
    const spawns = (await app.ipcCalls("spawn_pty")) as Array<{ connectionName: string }>;
    expect(spawns.some((s) => s.connectionName === "prod-api-01")).toBe(true);

    // Displays the dismissible handoff context banner in the terminal pane.
    const paneBanner = page.getByRole("region", { name: "Agent handoff context" });
    await expect(paneBanner).toBeVisible();
    await expect(paneBanner).toContainText("Handoff from Claude Code 2.0");
    await expect(paneBanner).toContainText(sampleHandoff.summary);
    await expect(paneBanner).toContainText("/var/log/nginx");

    // Pre-fills suggested command with newlines stripped and WITHOUT auto-executing.
    const commandInput = paneBanner.getByRole("textbox", { name: "Suggested handoff command" });
    await expect(commandInput).toHaveValue("tail -n 50 /var/log/nginx/error.log echo should-not-run");
    expect(await app.ipcCalls("write_pty")).toEqual([]);

    // Clicking "Insert command" types into the PTY strictly WITHOUT a trailing newline.
    await paneBanner.getByRole("button", { name: "Insert command" }).click();
    await app.waitForIpc("write_pty");
    const writes = (await app.ipcCalls("write_pty")) as Array<{ data: string }>;
    expect(writes).toHaveLength(1);
    expect(writes[0].data).toBe("tail -n 50 /var/log/nginx/error.log echo should-not-run");
    expect(writes[0].data).not.toMatch(/[\r\n]/);

    // Dismissing the handoff banner hides it while keeping the terminal tab open.
    await paneBanner.getByRole("button", { name: "Dismiss handoff banner" }).click();
    await expect(paneBanner).toHaveCount(0);
  });

  test("dismissing a handoff removes both the AttentionBanner notice and AiView card", async ({
    app,
    page,
  }) => {
    await seed(page, { runs: [liveRun], handoffs: [sampleHandoff] });
    await app.gotoApp();

    const attention = page.getByRole("region", { name: "Needs attention" });
    await expect(attention).toBeVisible();
    await attention.getByRole("button", { name: "Dismiss" }).click();

    await app.waitForIpc("ai_dismiss_handoff");
    expect(await app.ipcCalls("ai_dismiss_handoff")).toEqual([{ id: "handoff-1" }]);
    await expect(attention).toHaveCount(0);

    await app.nav("AI agents");
    await expect(page.getByRole("region", { name: "Agent handoffs" })).toHaveCount(0);
  });
});

test.describe("AI policy allow_tunnels opt-in toggle", () => {
  test("defaults to disabled, saves opt-in allow_tunnels, and shows read-only badge in AiSettings", async ({
    app,
    page,
  }) => {
    await seed(page, {
      settings: {
        policies: {
          default: {
            profile: "operate",
            scope: { tags: ["*"], hosts: [] },
            approval: { default: "out-of-band", in_client: [], two_person: [], two_person_hosts: [] },
            read_paths: [],
            deny_paths: [],
            write_paths: [],
            deny: [],
            budgets: { calls_per_min: 30, changes_per_run: 10, run_ttl: "2h", max_denials_per_min: 5 },
            redact: { vault_secrets: true, patterns: "default" },
            allow_tunnels: false,
          },
        },
      },
    });

    await openAiSettings(app, page);

    const policyPanel = page.getByRole("region", { name: "Policy default" });
    await expect(policyPanel).toContainText("Ephemeral tunnels: Disabled");
    await expect(policyPanel).not.toContainText("Loopback tunnels (127.0.0.1, max 4/run)");

    // Open policy editor modal -> Budgets & safety tab.
    await policyPanel.getByRole("button", { name: "Edit policy default" }).click();
    const dialog = page.getByRole("dialog", { name: "Edit policy: default" });
    await expect(dialog).toBeVisible();
    await dialog.getByRole("tab", { name: "Budgets & safety" }).click();

    const tunnelsToggle = dialog.getByLabel(
      /Allow loopback-only ephemeral tunnels \(127\.0\.0\.1, max 4\/run, auto-closed on stop\)/,
    );
    await expect(tunnelsToggle).toBeVisible();
    await expect(tunnelsToggle).not.toBeChecked();

    await tunnelsToggle.check();
    await expect(tunnelsToggle).toBeChecked();

    await dialog.getByRole("button", { name: "Save policy" }).click();
    await app.waitForIpc("ai_save_policy");

    const saved = (await app.ipcCalls("ai_save_policy")) as Array<{
      name: string;
      policy: { allow_tunnels?: boolean };
    }>;
    expect(saved).toHaveLength(1);
    expect(saved[0].name).toBe("default");
    expect(saved[0].policy.allow_tunnels).toBe(true);

    // Read-only badge appears in AiSettings after save.
    await expect(policyPanel).toContainText("Loopback tunnels (127.0.0.1, max 4/run)");
    await expect(policyPanel).toContainText(
      "Allow loopback-only ephemeral tunnels (127.0.0.1, max 4/run, auto-closed on stop)",
    );
  });
});
