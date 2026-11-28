import { test, expect, type Page } from "./fixtures/app";

/**
 * Track 3A — Desktop Parity: Cloud-Native Transports & 5 New Inventory Providers.
 *
 * Covers:
 * - Creating and editing hosts with AWS SSM, GCP IAP, Cloudflare Access (`cf://` & `cloudflared://`),
 *   and Azure Bastion route modes in `ConnectionModal.svelte` (URI round-trip & validation).
 * - Compact route chips (`SSM`, `IAP`, `CF`, `AZ`, `Jump`, `KRB`) on host rows in `ConnectionsView.svelte`.
 * - Adding and displaying the 5 new inventory providers (`terraform`, `kubernetes`, `azure`, `hetzner`,
 *   `digitalocean`) in `SourcesSettings.svelte` and `SourceBadge.svelte`.
 */

const dialog = (page: Page, name: string) => page.getByRole("dialog", { name });
const row = (page: Page, name: string) => page.locator("tbody tr").filter({ hasText: name });

async function pickCustomSelect(page: Page, triggerId: string, optionName: RegExp | string) {
  await page.locator(`#${triggerId}`).click();
  await page.getByRole("option", { name: optionName }).click();
}

test.describe("cloud transport routes in ConnectionModal", () => {
  test("creates AWS SSM, GCP IAP, Cloudflare Access, and Azure Bastion hosts with exact URIs", async ({
    app,
    page,
  }) => {
    await app.gotoApp();

    // 1) AWS SSM with region + profile
    await page.keyboard.press("n");
    let modal = dialog(page, "New host");
    await expect(modal).toBeVisible();
    await page.locator("#c-name").fill("ec2-ssm-prod");
    await page.locator("#c-host").fill("i-0123456789abcdef0");
    await page.locator("#c-user").fill("ec2-user");
    await modal.getByRole("button", { name: /Connection options/ }).click();
    await pickCustomSelect(page, "c-route-mode", /AWS SSM/);
    await page.locator("#c-ssm-region").fill("eu-west-1");
    await page.locator("#c-ssm-profile").fill("prod");
    await expect(modal.locator("[data-route-uri]")).toHaveText("ssm://eu-west-1?profile=prod");
    await modal.getByRole("button", { name: "Add host" }).click();

    await app.waitForIpc("add_connection", 1);
    expect((await app.ipcCalls("add_connection"))[0]).toMatchObject({
      name: "ec2-ssm-prod",
      host: "i-0123456789abcdef0",
      bastion: "ssm://eu-west-1?profile=prod",
      bastionUser: null,
    });
    await expect(row(page, "ec2-ssm-prod").locator('[data-route-badge="aws_ssm"]')).toHaveText("SSM");

    // 2) GCP IAP (validates required project + zone before saving)
    await page.locator(".view-header").getByRole("button", { name: "New host" }).click();
    modal = dialog(page, "New host");
    await page.locator("#c-name").fill("gce-iap-web");
    await page.locator("#c-host").fill("web-1");
    await modal.getByRole("button", { name: /Connection options/ }).click();
    await pickCustomSelect(page, "c-route-mode", /GCP IAP/);
    await modal.getByRole("button", { name: "Add host" }).click();
    await expect(page.locator("#c-iap-project-error")).toHaveText("GCP project is required");
    await expect(page.locator("#c-iap-zone-error")).toHaveText("GCP zone is required");

    await page.locator("#c-iap-project").fill("my-gcp-proj");
    await page.locator("#c-iap-zone").fill("europe-west1-b");
    await expect(modal.locator("[data-route-uri]")).toHaveText("iap://my-gcp-proj/europe-west1-b");
    await modal.getByRole("button", { name: "Add host" }).click();

    await app.waitForIpc("add_connection", 2);
    expect((await app.ipcCalls("add_connection"))[1]).toMatchObject({
      name: "gce-iap-web",
      bastion: "iap://my-gcp-proj/europe-west1-b",
    });
    await expect(row(page, "gce-iap-web").locator('[data-route-badge="gcp_iap"]')).toHaveText("IAP");

    // 3) Cloudflare Access
    await page.locator(".view-header").getByRole("button", { name: "New host" }).click();
    modal = dialog(page, "New host");
    await page.locator("#c-name").fill("cf-edge");
    await page.locator("#c-host").fill("ssh.example.com");
    await modal.getByRole("button", { name: /Connection options/ }).click();
    await pickCustomSelect(page, "c-route-mode", /Cloudflare Access/);
    await expect(modal.locator("[data-route-uri]")).toHaveText("cloudflared://");
    await modal.getByRole("button", { name: "Add host" }).click();

    await app.waitForIpc("add_connection", 3);
    expect((await app.ipcCalls("add_connection"))[2]).toMatchObject({
      name: "cf-edge",
      bastion: "cloudflared://",
    });
    await expect(row(page, "cf-edge").locator('[data-route-badge="cloudflare"]')).toHaveText("CF");

    // 4) Azure Bastion
    await page.locator(".view-header").getByRole("button", { name: "New host" }).click();
    modal = dialog(page, "New host");
    await page.locator("#c-name").fill("az-vm-01");
    await page.locator("#c-host").fill("/subscriptions/sub-1/resourceGroups/rg-prod/providers/Microsoft.Compute/virtualMachines/vm-1");
    await modal.getByRole("button", { name: /Connection options/ }).click();
    await pickCustomSelect(page, "c-route-mode", /Azure Bastion/);
    await page.locator("#c-az-rg").fill("rg-prod");
    await page.locator("#c-az-bastion").fill("bastion-eu");
    await expect(modal.locator("[data-route-uri]")).toHaveText("az-bastion://rg-prod/bastion-eu");
    await modal.getByRole("button", { name: "Add host" }).click();

    await app.waitForIpc("add_connection", 4);
    expect((await app.ipcCalls("add_connection"))[3]).toMatchObject({
      name: "az-vm-01",
      bastion: "az-bastion://rg-prod/bastion-eu",
    });
    await expect(row(page, "az-vm-01").locator('[data-route-badge="azure_bastion"]')).toHaveText("AZ");
  });

  test("round-trips existing cloud URIs (including cf:// alias) when editing", async ({
    app,
    page,
  }) => {
    await app.gotoApp();

    // Create a host via SSM first, then re-open it in Edit mode and update region.
    await page.keyboard.press("n");
    let modal = dialog(page, "New host");
    await page.locator("#c-name").fill("ssm-roundtrip");
    await page.locator("#c-host").fill("i-0abc123");
    await modal.getByRole("button", { name: /Connection options/ }).click();
    await pickCustomSelect(page, "c-route-mode", /AWS SSM/);
    await page.locator("#c-ssm-region").fill("us-east-1");
    await page.locator("#c-ssm-profile").fill("staging");
    await modal.getByRole("button", { name: "Add host" }).click();
    await app.waitForIpc("add_connection", 1);

    await page.getByRole("button", { name: "More actions for ssm-roundtrip" }).click();
    await page.getByRole("menuitem", { name: "Edit" }).click();
    modal = dialog(page, "Edit host");
    await expect(modal).toBeVisible();

    // Options auto-expanded and structured fields pre-populated from URI.
    await expect(page.locator("#c-route-mode")).toContainText("AWS SSM");
    await expect(page.locator("#c-ssm-region")).toHaveValue("us-east-1");
    await expect(page.locator("#c-ssm-profile")).toHaveValue("staging");

    // Update region and clear profile -> saves `ssm://eu-central-1`.
    await page.locator("#c-ssm-region").fill("eu-central-1");
    await page.locator("#c-ssm-profile").fill("");
    await modal.getByRole("button", { name: "Save changes" }).click();

    await app.waitForIpc("edit_connection", 1);
    expect((await app.ipcCalls("edit_connection"))[0]).toMatchObject({
      name: "ssm-roundtrip",
      bastion: "ssm://eu-central-1",
    });
  });
});

test.describe("route chips & new inventory source badges on host rows", () => {
  test.use({
    mockOptions: {
      overrides: {
        get_connections: () => [
          {
            id: "c-ssm",
            name: "aws-app",
            host: "i-0123",
            user: "ec2-user",
            port: 22,
            tags: ["prod"],
            use_kerberos: false,
            forward_agent: false,
            bastion: "ssm://eu-west-1?profile=prod",
            source_id: "src-tf",
            created_at: "2030-01-01T00:00:00Z",
          },
          {
            id: "c-iap",
            name: "gcp-node",
            host: "gce-1",
            user: "ubuntu",
            port: 22,
            tags: [],
            use_kerberos: false,
            forward_agent: false,
            bastion: "iap://acme/europe-west1-b",
            source_id: "src-k8s",
            created_at: "2030-01-01T00:00:00Z",
          },
          {
            id: "c-cf",
            name: "cf-host",
            host: "ssh.acme.dev",
            user: "deploy",
            port: 22,
            tags: [],
            use_kerberos: false,
            forward_agent: false,
            bastion: "cf://",
            source_id: "src-hz",
            created_at: "2030-01-01T00:00:00Z",
          },
          {
            id: "c-az",
            name: "az-vm",
            host: "/subscriptions/1/vm",
            user: "azureuser",
            port: 22,
            tags: [],
            use_kerberos: false,
            forward_agent: false,
            bastion: "az-bastion://rg-eu/bastion-1",
            source_id: "src-az",
            created_at: "2030-01-01T00:00:00Z",
          },
          {
            id: "c-krb",
            name: "krb-db",
            host: "db.corp",
            user: "postgres",
            port: 22,
            tags: [],
            use_kerberos: true,
            forward_agent: false,
            source_id: "src-do",
            created_at: "2030-01-01T00:00:00Z",
          },
        ],
        list_sources: () => [
          { id: "src-tf", name: "infra-tf", kind: "terraform", config: {}, created_at: "2030-01-01T00:00:00Z" },
          { id: "src-k8s", name: "eks-eu", kind: "kubernetes", config: {}, created_at: "2030-01-01T00:00:00Z" },
          { id: "src-az", name: "azure-prod", kind: "azure", config: {}, created_at: "2030-01-01T00:00:00Z" },
          { id: "src-hz", name: "hetzner-fsn", kind: "hetzner", config: {}, created_at: "2030-01-01T00:00:00Z" },
          { id: "src-do", name: "do-fra1", kind: "digitalocean", config: {}, created_at: "2030-01-01T00:00:00Z" },
        ],
      },
    },
  });

  test("renders SSM, IAP, CF, AZ, KRB route chips and styled SourceBadges for all 5 new providers", async ({
    app,
    page,
  }) => {
    await app.gotoApp();

    await expect(row(page, "aws-app").locator('[data-route-badge="aws_ssm"]')).toHaveText("SSM");
    await expect(row(page, "aws-app").locator('[data-source-kind="terraform"]')).toContainText("infra-tf");

    await expect(row(page, "gcp-node").locator('[data-route-badge="gcp_iap"]')).toHaveText("IAP");
    await expect(row(page, "gcp-node").locator('[data-source-kind="kubernetes"]')).toContainText("eks-eu");

    await expect(row(page, "cf-host").locator('[data-route-badge="cloudflare"]')).toHaveText("CF");
    await expect(row(page, "cf-host").locator('[data-source-kind="hetzner"]')).toContainText("hetzner-fsn");

    await expect(row(page, "az-vm").locator('[data-route-badge="azure_bastion"]')).toHaveText("AZ");
    await expect(row(page, "az-vm").locator('[data-source-kind="azure"]')).toContainText("azure-prod");

    await expect(row(page, "krb-db").locator('[data-route-badge="kerberos"]')).toHaveText("KRB");
    await expect(row(page, "krb-db").locator('[data-source-kind="digitalocean"]')).toContainText("do-fra1");
  });
});

test.describe("5 new inventory source providers in SourcesSettings", () => {
  test("adds terraform, kubernetes, azure, hetzner, and digitalocean sources with provider configs", async ({
    app,
    page,
  }) => {
    await app.gotoApp();
    await app.nav("Settings");
    await page.locator('nav[aria-label="Settings sections"]').getByRole("button", { name: "Sources", exact: true }).click();
    await expect(page.getByRole("heading", { name: "Inventory sources" })).toBeVisible();

    const cases: Array<{
      name: string;
      kindLabel: RegExp;
      kind: string;
      fill: () => Promise<void>;
      expectedConfig: Record<string, unknown>;
      badgeText: string;
    }> = [
      {
        name: "tf-prod",
        kindLabel: /^Terraform/,
        kind: "terraform",
        fill: async () => {
          await page.locator("#source-terraform-path").fill("./prod.tfstate");
          await pickCustomSelect(page, "source-terraform-address", /Public IP/);
          await page.locator("#source-ssh-user").fill("ubuntu");
          await page.locator("#source-bastion").fill("ssm://eu-west-1");
        },
        expectedConfig: {
          path: "./prod.tfstate",
          address: "public",
          user: "ubuntu",
          bastion: "ssm://eu-west-1",
        },
        badgeText: "Terraform",
      },
      {
        name: "k8s-prod",
        kindLabel: /^Kubernetes/,
        kind: "kubernetes",
        fill: async () => {
          await page.locator("#source-k8s-context").fill("prod-eu");
          await pickCustomSelect(page, "source-k8s-address", /External IP/);
        },
        expectedConfig: {
          profile: "prod-eu",
          address: "external",
        },
        badgeText: "Kubernetes",
      },
      {
        name: "az-west",
        kindLabel: /^Azure VMs/,
        kind: "azure",
        fill: async () => {
          await pickCustomSelect(page, "source-azure-address", /Public IP/);
          await page.locator("#source-bastion").fill("az-bastion://rg-west/bastion-1");
        },
        expectedConfig: {
          address: "public",
          bastion: "az-bastion://rg-west/bastion-1",
        },
        badgeText: "Azure VMs",
      },
      {
        name: "hz-eu",
        kindLabel: /^Hetzner Cloud/,
        kind: "hetzner",
        fill: async () => {
          await pickCustomSelect(page, "source-hetzner-address", /Private IP/);
        },
        expectedConfig: {
          address: "private",
        },
        badgeText: "Hetzner Cloud",
      },
      {
        name: "do-fra",
        kindLabel: /^DigitalOcean/,
        kind: "digitalocean",
        fill: async () => {
          await page.locator("#source-ssh-user").fill("root");
        },
        expectedConfig: {
          user: "root",
        },
        badgeText: "DigitalOcean",
      },
    ];

    for (let i = 0; i < cases.length; i++) {
      const c = cases[i];
      await page.getByRole("button", { name: "Add source" }).first().click();
      await page.locator("#source-name").fill(c.name);
      await pickCustomSelect(page, "source-kind", c.kindLabel);
      await c.fill();
      await page.locator(".settings-group").getByRole("button", { name: "Add source" }).click();

      await app.waitForIpc("add_source", i + 1);
      const calls = await app.ipcCalls("add_source");
      expect(calls[i]).toEqual({
        name: c.name,
        kind: c.kind,
        config: c.expectedConfig,
      });

      const sourceRow = page.locator(`[data-source-row="${c.name}"]`);
      await expect(sourceRow).toBeVisible();
      await expect(sourceRow.locator(`[data-source-kind="${c.kind}"]`)).toHaveText(c.badgeText);
    }
  });
});
