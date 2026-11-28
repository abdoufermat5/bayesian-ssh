import { test, expect } from "./fixtures/app";

/**
 * Track 3B Desktop Parity E2E coverage:
 *  - SSH user certificate badges (Valid · TTL, Expiring soon, Expired), key_id, and principals in KeysView.
 *  - Active-environment-scoped certificate expiry notices in AttentionBanner (and clearing on env switch).
 *  - Bayesian "Why this rank?" popover triggered from HostActions and CommandPalette.
 */

test.describe("SSH user certificate inspection", () => {
  test.use({
    mockOptions: {
      overrides: {
        list_ssh_keys: () => [
          {
            name: "id_ed25519_prod",
            key_type: "ED25519",
            fingerprint: "SHA256:ProdCertKey01",
            comment: "prod@laptop",
            public_key: "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMockProdCert001 prod@laptop",
            public_key_path: "/home/me/.ssh/id_ed25519_prod.pub",
            private_key_path: "/home/me/.ssh/id_ed25519_prod",
            private_key_permission: "0600 (SECURE)",
            is_secure: true,
            cert_status: {
              cert_path: "/home/me/.ssh/id_ed25519_prod-cert.pub",
              key_id: "alice@corp.example",
              principals: ["deploy", "ops"],
              valid_after: 1_700_000_000,
              valid_before: 1_700_028_800,
              valid: true,
              expired: false,
              expiring_soon: false,
              seconds_remaining: 7_500,
              summary: "cert valid (2h 5m left, principals: deploy,ops)",
            },
          },
          {
            name: "id_ed25519_expiring",
            key_type: "ED25519",
            fingerprint: "SHA256:ExpiringCertKey02",
            comment: "staging@laptop",
            public_key: "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMockExpiring002 staging@laptop",
            public_key_path: "/home/me/.ssh/id_ed25519_expiring.pub",
            private_key_path: "/home/me/.ssh/id_ed25519_expiring",
            private_key_permission: "0600 (SECURE)",
            is_secure: true,
            cert_status: {
              cert_path: "/home/me/.ssh/id_ed25519_expiring-cert.pub",
              key_id: "staging-bot@corp.example",
              principals: ["ubuntu"],
              valid_after: 1_700_000_000,
              valid_before: 1_700_000_900,
              valid: true,
              expired: false,
              expiring_soon: true,
              seconds_remaining: 900,
              summary: "cert valid (15m left, principals: ubuntu)",
            },
          },
          {
            name: "id_ed25519_expired",
            key_type: "ED25519",
            fingerprint: "SHA256:ExpiredCertKey03",
            comment: "legacy@laptop",
            public_key: "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMockExpired003 legacy@laptop",
            public_key_path: "/home/me/.ssh/id_ed25519_expired.pub",
            private_key_path: "/home/me/.ssh/id_ed25519_expired",
            private_key_permission: "0600 (SECURE)",
            is_secure: true,
            cert_status: {
              cert_path: "/home/me/.ssh/id_ed25519_expired-cert.pub",
              key_id: "old-admin@corp.example",
              principals: ["root"],
              valid_after: 1_699_900_000,
              valid_before: 1_699_990_000,
              valid: false,
              expired: true,
              expiring_soon: false,
              seconds_remaining: -600,
              summary: "cert EXPIRED (10m ago, principals: root)",
            },
          },
          {
            name: "id_plain",
            key_type: "ED25519",
            fingerprint: "SHA256:PlainKey04",
            comment: "plain@laptop",
            public_key: "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMockPlain004 plain@laptop",
            public_key_path: "/home/me/.ssh/id_plain.pub",
            private_key_path: "/home/me/.ssh/id_plain",
            private_key_permission: "0600 (SECURE)",
            is_secure: true,
            cert_status: null,
          },
        ],
      },
    },
  });

  test("renders Valid, Expiring soon, and Expired badges with key_id and principals in KeysView", async ({
    app,
    page,
  }) => {
    await app.gotoApp();
    await app.nav("Keys");

    await expect(page.getByRole("columnheader", { name: "Certificate" })).toBeVisible();

    const prodCell = page.locator('[data-cert-cell="id_ed25519_prod"]');
    await expect(prodCell).toContainText("Valid · 2h 5m");
    await expect(prodCell).toContainText("alice@corp.example");
    await expect(prodCell).toContainText("deploy");
    await expect(prodCell).toContainText("ops");

    const expiringCell = page.locator('[data-cert-cell="id_ed25519_expiring"]');
    await expect(expiringCell).toContainText("Expiring soon · 15m");
    await expect(expiringCell).toContainText("staging-bot@corp.example");
    await expect(expiringCell).toContainText("ubuntu");

    const expiredCell = page.locator('[data-cert-cell="id_ed25519_expired"]');
    await expect(expiredCell).toContainText("Expired");
    await expect(expiredCell).toContainText("old-admin@corp.example");
    await expect(expiredCell).toContainText("root");

    const plainRow = page.locator("tr", { hasText: "id_plain" });
    await expect(plainRow.getByLabel("No certificate")).toBeVisible();
  });
});

test.describe("Active-environment cert expiry notices", () => {
  test.use({
    mockOptions: {
      overrides: {
        set_active_env: (a) => {
          const w = window as unknown as { __TEST_ACTIVE_ENV?: string };
          w.__TEST_ACTIVE_ENV = (a as { name?: string })?.name || "default";
          return null;
        },
        get_workspace_info: () => {
          const w = window as unknown as { __TEST_ACTIVE_ENV?: string };
          const env = w.__TEST_ACTIVE_ENV || "default";
          return {
            active_env: env,
            config_root: "/home/me/.config/bayesian-ssh",
            env_dir: `/home/me/.config/bayesian-ssh/envs/${env}`,
            config_path: `/home/me/.config/bayesian-ssh/envs/${env}/config.json`,
            database_path: `/home/me/.config/bayesian-ssh/envs/${env}/db.sqlite`,
            ssh_config_path: "/home/me/.ssh/config",
            default_user: "root",
            default_port: 22,
            search_mode: "bayesian",
            log_level: "info",
            auto_save_history: true,
            max_history_size: 1000,
          };
        },
        list_environments: () => {
          const w = window as unknown as { __TEST_ACTIVE_ENV?: string };
          const env = w.__TEST_ACTIVE_ENV || "default";
          return [
            { name: "default", is_active: env === "default" },
            { name: "work", is_active: env === "work" },
          ];
        },
        check_env_cert_expiry: () => {
          const w = window as unknown as { __TEST_ACTIVE_ENV?: string };
          const env = w.__TEST_ACTIVE_ENV || "default";
          if (env !== "default") return [];
          return [
            {
              key_path: "~/.ssh/id_ed25519_expired",
              cert_path: "/home/me/.ssh/id_ed25519_expired-cert.pub",
              key_id: "old-admin@corp.example",
              principals: ["root"],
              expired: true,
              expiring_soon: false,
              seconds_remaining: -600,
              valid_before: 1_699_990_000,
              summary: "cert EXPIRED (10m ago, principals: root)",
              connection_names: ["prod-api-01"],
            },
            {
              key_path: "~/.ssh/id_ed25519_expiring",
              cert_path: "/home/me/.ssh/id_ed25519_expiring-cert.pub",
              key_id: "deploy@corp.example",
              principals: ["deploy"],
              expired: false,
              expiring_soon: true,
              seconds_remaining: 720,
              valid_before: 1_700_000_720,
              summary: "cert valid (12m left, principals: deploy)",
              connection_names: ["prod-api-02"],
            },
          ];
        },
      },
    },
  });

  test("surfaces env-scoped cert expiry notices in AttentionBanner, navigates to Keys, and clears on env switch", async ({
    app,
    page,
  }) => {
    await app.gotoApp();
    await app.waitForIpc("check_env_cert_expiry");

    const region = page.getByRole("region", { name: "Needs attention" });
    await expect(region).toBeVisible();
    await expect(region).toContainText("SSH certificate expired (id_ed25519_expired · 10m ago)");
    await expect(region).toContainText("SSH certificate expiring soon (id_ed25519_expiring · 12m left)");

    // Clicking "View keys" navigates directly to the Keys view.
    await region.getByRole("button", { name: "View keys" }).first().click();
    await expect(page.getByRole("heading", { level: 1 })).toHaveText("Keys");

    // Switching to an environment without expiring certs clears the notices.
    await page.locator(".sidebar").getByRole("button", { name: /Profile|default/i }).first().click();
    await page.getByRole("menuitemradio", { name: "work" }).click();

    await expect(region).toHaveCount(0);
  });
});

test.describe('Bayesian "Why this rank?" inspector', () => {
  test("opens WhyRankPopover from HostActions menu and displays factor breakdown bars", async ({
    app,
    page,
  }) => {
    await app.gotoApp();

    await page.getByRole("button", { name: "More actions for prod-api-01" }).click();
    const menu = page.getByRole("menu", { name: "Actions for prod-api-01" });
    await menu.getByRole("menuitem", { name: "Why this rank?" }).click();

    await app.waitForIpc("explain_connection_rank");
    const calls = await app.ipcCalls("explain_connection_rank");
    expect(calls).toEqual([{ nameOrId: "id-0", query: null }]);

    const dialog = page.getByRole("dialog", { name: "Why this rank: prod-api-01" });
    await expect(dialog).toBeVisible();
    await expect(dialog.locator("[data-why-rank]")).toContainText("Rank #1 of 8");
    await expect(dialog.locator("[data-why-score]")).toContainText("Score 2.15");
    await expect(dialog.locator("[data-why-context-factor]")).toContainText("×4.25");

    // All base and context factors render their breakdown rows.
    await expect(dialog.locator('[data-why-factor="frequency"]')).toContainText("Frequency prior");
    await expect(dialog.locator('[data-why-factor="recency"]')).toContainText("Recency");
    await expect(dialog.locator('[data-why-factor="success"]')).toContainText("Success rate");
    await expect(dialog.locator('[data-why-factor="repo"]')).toContainText("~/work/api");
    await expect(dialog.locator('[data-why-factor="branch"]')).toContainText("main");
    await expect(dialog.locator('[data-why-factor="hour"]')).toContainText("14:00");
    await expect(dialog.locator('[data-why-factor="weekday"]')).toContainText("Wednesday");
    await expect(dialog.locator('[data-why-factor="after_prev"]')).toContainText("staging-web");
    await expect(dialog.locator('[data-why-factor="network"]')).toContainText("net:tailscale0");

    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
  });

  test("opens WhyRankPopover from CommandPalette host verbs", async ({ app, page }) => {
    await app.gotoApp();
    await app.openPalette();

    const palette = page.getByRole("dialog", { name: "Command palette" });
    const verbs = palette.getByRole("group", { name: /^Actions for / });
    await expect(verbs.getByRole("button", { name: /Why this rank\?/ })).toBeVisible();

    await verbs.getByRole("button", { name: /Why this rank\?/ }).click();
    await expect(palette).toBeHidden();

    await app.waitForIpc("explain_connection_rank");
    const dialog = page.getByRole("dialog", { name: /^Why this rank: / });
    await expect(dialog).toBeVisible();
    await expect(dialog.locator('[data-why-factor="frequency"]')).toBeVisible();
    await expect(dialog.locator('[data-why-factor="network"]')).toContainText("net:tailscale0");

    await dialog.getByRole("button", { name: "Close" }).click();
    await expect(dialog).toBeHidden();
  });
});
