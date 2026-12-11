import { test, expect } from "./fixtures/app";

/**
 * First-run onboarding stepper (OnboardingModal.svelte).
 *
 * With `needs_onboarding` true the app renders the full-screen stepper instead
 * of the shell. Driving every step to completion must send the exact
 * `complete_onboarding` payload (built from the component's real fields) and
 * then swap the stepper for `.app-shell`.
 */

test.use({ mockOptions: { onboarding: true } });

const SETUP = { role: "main" as const, name: "First-run setup" };

test("stepper drives to completion and submits the exact onboarding payload", async ({
  app,
  page,
}) => {
  await app.gotoApp();

  const setup = page.getByRole(SETUP.role, { name: SETUP.name });
  await expect(page.locator(".app-shell")).toHaveCount(0);

  // Step 1 — Welcome: "Set up this machine" is the default choice.
  await expect(page.getByRole("heading", { name: "Welcome to Bayesian SSH" })).toBeVisible();
  await expect(page.getByRole("radio", { name: /Set up this machine/ })).toBeChecked();
  await page.getByRole("button", { name: "Get started" }).click();

  // Step 2 — Profile & import (defaults, fuzzy search, and OpenSSH import).
  await expect(page.getByRole("heading", { name: "Profile & import" })).toBeVisible();
  await page.locator("#ob-profile").fill("work");
  await page.locator("#ob-user").fill("deploy");
  await page.locator("#ob-port").fill("2222");
  await page.locator("#ob-agent").check();
  await page.locator("#ob-fuzzy").check();
  await expect(page.locator("#ob-import")).toBeChecked();
  await page.locator("#ob-ssh-config").fill("~/.ssh/config");
  await page.getByRole("button", { name: "Continue" }).click();

  // Step 3 — Appearance & finish.
  await expect(page.getByRole("heading", { name: "Appearance" })).toBeVisible();
  await page.getByRole("radio", { name: /^Light/ }).click();
  await page.getByRole("button", { name: "Open Bayesian SSH" }).click();

  await app.waitForIpc("complete_onboarding", 1);
  const calls = (await app.ipcCalls("complete_onboarding")) as Array<{ payload: unknown }>;
  expect(calls).toHaveLength(1);
  expect(calls[0]).toEqual({
    payload: {
      profile_name: "work",
      create_profile: true,
      default_user: "deploy",
      default_port: 2222,
      ssh_config_path: "~/.ssh/config",
      theme: "light",
      auto_start_agent: true,
      import_ssh_config: true,
      fuzzy_search: true,
    },
  });

  // Completion reveals the main shell and unmounts the stepper.
  await expect(page.locator(".app-shell")).toBeVisible();
  await expect(setup).toHaveCount(0);
});

test.describe("failed completion", () => {
  test.use({
    mockOptions: {
      onboarding: true,
      overrides: {
        complete_onboarding: () => {
          throw "SSH config file not found: /custom/missing";
        },
      },
    },
  });

  test("surfaces completion errors inline and in a toast on the last step", async ({
    app,
    page,
  }) => {
    await app.gotoApp();

    await page.getByRole("button", { name: "Get started" }).click();
    await page.getByRole("button", { name: "Continue" }).click();
    await expect(page.getByRole("heading", { name: "Appearance" })).toBeVisible();

    await page.getByRole("button", { name: "Open Bayesian SSH" }).click();
    await app.waitForIpc("complete_onboarding", 1);

    const setup = page.getByRole(SETUP.role, { name: SETUP.name });
    await expect(setup.getByRole("alert")).toContainText(
      "Setup failed: SSH config file not found: /custom/missing",
    );
    await expect(
      page.getByRole("button", { name: "Dismiss notification" }),
    ).toBeVisible();

    // Going back clears the inline error so the user can adjust step 2.
    await page.getByRole("button", { name: "Back" }).click();
    await expect(setup.getByRole("alert")).toHaveCount(0);
  });
});
