import { test, expect, type Page, type AppFixture } from "./fixtures/app";
import { parseOsc7Cwd, parseOsc133, isSafeRemotePath } from "../src/lib/utils/terminal-safety";
import {
  CommandBlockBuffer,
  MAX_COMMAND_BLOCKS,
  SNIPPET_PREFILL_EVENT,
  pruneEvictedBlocks,
  readBlockCommand,
  readBlockOutput,
} from "../src/lib/utils/terminal-blocks";

const ESC = "\x1b";
const BEL = "\x07";
const osc7 = (uri: string) => `${ESC}]7;${uri}${BEL}`;
const osc133 = (payload: string) => `${ESC}]133;${payload}${BEL}`;

async function connectHost(app: AppFixture, page: Page, host: string): Promise<string> {
  await page.getByRole("button", { name: `Connect to ${host}`, exact: true }).click();
  await expect.poll(async () => (await app.ipcCalls("spawn_pty")).length).toBeGreaterThan(0);
  const calls = (await app.ipcCalls("spawn_pty")) as Array<{ sessionId: string }>;
  return calls[calls.length - 1].sessionId;
}

function makeFakeTerm(lines: Array<{ text: string; isWrapped?: boolean }>, baseY = 0, cursorY = 0) {
  return {
    buffer: {
      active: {
        length: lines.length,
        baseY,
        cursorY,
        getLine(y: number) {
          const entry = lines[y];
          if (!entry) return undefined;
          return {
            isWrapped: Boolean(entry.isWrapped),
            translateToString(trimRight = false, startCol = 0, endCol?: number) {
              const sliced = entry.text.slice(startCol, endCol);
              return trimRight ? sliced.replace(/\s+$/, "") : sliced;
            },
          };
        },
      },
    },
  };
}

test.describe("unit — OSC 7 & OSC 133 parsing and ring buffer", () => {
  test("parseOsc7Cwd accepts valid absolute file URIs and rejects controls, relative paths, and '..' traversal", () => {
    expect(parseOsc7Cwd("file://prod-api-01/var/log/nginx")).toBe("/var/log/nginx");
    expect(parseOsc7Cwd("file:///tmp/my%20dir/")).toBe("/tmp/my dir");
    expect(parseOsc7Cwd("file://host/")).toBe("/");
    expect(parseOsc7Cwd("file://host/var/foo..bar/baz")).toBe("/var/foo..bar/baz");
    expect(parseOsc7Cwd("FILE://host/opt//app/./bin")).toBe("/opt/app/bin");

    // Reject traversal segments (raw and percent-encoded)
    expect(parseOsc7Cwd("file://host/..")).toBeNull();
    expect(parseOsc7Cwd("file://host/var/../etc")).toBeNull();
    expect(parseOsc7Cwd("file://host/var/..")).toBeNull();
    expect(parseOsc7Cwd("file://host/var/%2e%2e/etc")).toBeNull();
    expect(parseOsc7Cwd("file://host/%2e%2e%2fetc")).toBeNull();

    // Reject control characters (raw and percent-encoded)
    expect(parseOsc7Cwd("file://host/var/log\nrm -rf /")).toBeNull();
    expect(parseOsc7Cwd("file://host/var/log\r")).toBeNull();
    expect(parseOsc7Cwd("file://host/var/log\x00evil")).toBeNull();
    expect(parseOsc7Cwd("file://host/var/log\x1b[31m")).toBeNull();
    expect(parseOsc7Cwd("file://host/var/log\x7f")).toBeNull();
    expect(parseOsc7Cwd("file://host/var/log%00")).toBeNull();
    expect(parseOsc7Cwd("file://host/var/log%0a")).toBeNull();
    expect(parseOsc7Cwd("file://host/var/log%1b")).toBeNull();

    // Reject non-file URIs, relative paths, missing paths, and malformed percent-encoding
    expect(parseOsc7Cwd("http://host/var/log")).toBeNull();
    expect(parseOsc7Cwd("/var/log")).toBeNull();
    expect(parseOsc7Cwd("var/log")).toBeNull();
    expect(parseOsc7Cwd("file://host")).toBeNull();
    expect(parseOsc7Cwd("file://host/%ZZ")).toBeNull();
    expect(parseOsc7Cwd("")).toBeNull();

    // Safe path helper
    expect(isSafeRemotePath("~")).toBe(true);
    expect(isSafeRemotePath("/var/log")).toBe(true);
    expect(isSafeRemotePath("/var/../etc")).toBe(false);
    expect(isSafeRemotePath("relative/dir")).toBe(false);
    expect(isSafeRemotePath("/tmp/bad\n")).toBe(false);
  });

  test("parseOsc133 captures A, B, C, D and exit codes", () => {
    expect(parseOsc133("A")).toEqual({ kind: "prompt-start" });
    expect(parseOsc133("A;aid=42")).toEqual({ kind: "prompt-start" });
    expect(parseOsc133("B")).toEqual({ kind: "command-start" });
    expect(parseOsc133("C")).toEqual({ kind: "output-start" });
    expect(parseOsc133("D")).toEqual({ kind: "command-done", exitCode: null });
    expect(parseOsc133("D;0")).toEqual({ kind: "command-done", exitCode: 0 });
    expect(parseOsc133("D;127;aid=42")).toEqual({ kind: "command-done", exitCode: 127 });
    expect(parseOsc133("D;err=2")).toEqual({ kind: "command-done", exitCode: 2 });
    expect(parseOsc133("Z")).toBeNull();
    expect(parseOsc133("")).toBeNull();
  });

  test("CommandBlockBuffer caps at 100 blocks, evicts below baseY, and extracts command/output from buffer", () => {
    const ring = new CommandBlockBuffer();
    expect(MAX_COMMAND_BLOCKS).toBe(100);

    // Emit 125 complete A -> B -> C -> D blocks
    for (let i = 0; i < 125; i++) {
      const baseRow = i * 3;
      const t0 = 1_000_000 + i * 100;
      ring.handleOsc133({ kind: "prompt-start" }, { row: baseRow, col: 0 }, t0);
      ring.handleOsc133({ kind: "command-start" }, { row: baseRow, col: 2 }, t0 + 5);
      ring.handleOsc133({ kind: "output-start" }, { row: baseRow + 1, col: 0 }, t0 + 10);
      ring.handleOsc133({ kind: "command-done", exitCode: i % 3 }, { row: baseRow + 3, col: 0 }, t0 + 35);
    }

    const blocks = ring.getBlocks();
    expect(blocks).toHaveLength(100);
    // Oldest 25 blocks (0..24) were evicted; first remaining is i=25 (promptRow=75)
    expect(blocks[0].promptRow).toBe(25 * 3);
    expect(blocks[99].promptRow).toBe(124 * 3);
    expect(blocks[99].exitCode).toBe(124 % 3);
    expect(blocks[99].durationMs).toBe(25);

    // Pure scrollback eviction helper prunes blocks below baseY
    const prunedPure = pruneEvictedBlocks(blocks, 300);
    expect(prunedPure.every((b) => b.promptRow >= 300)).toBe(true);
    expect(prunedPure.length).toBe(25); // rows 300..372 (i=100..124)

    // In-place eviction on the ring buffer
    const removed = ring.pruneEvicted(300);
    expect(removed).toBe(75);
    expect(ring.size).toBe(25);

    // Navigation steps up chronologically and returns to bottom when stepping down past newest
    const up1 = ring.navigate("up");
    expect(up1.moved).toBe(true);
    expect(up1.block?.promptRow).toBe(124 * 3);
    const up2 = ring.navigate("up");
    expect(up2.block?.promptRow).toBe(123 * 3);
    const down1 = ring.navigate("down");
    expect(down1.block?.promptRow).toBe(124 * 3);
    const down2 = ring.navigate("down");
    expect(down2.moved).toBe(true);
    expect(down2.block).toBeNull();

    // Direct buffer extraction (with soft-wrap + prompt stripping, zero duplicated output storage)
    const fakeTerm = makeFakeTerm(
      [
        { text: "deploy@prod:~$ kubectl get pods -n " },
        { text: "production", isWrapped: true },
        { text: "NAME          READY   STATUS" },
        { text: "api-0         1/1     Running" },
        { text: "deploy@prod:~$ " },
      ],
      0,
      4,
    );
    const block = {
      id: 1,
      promptRow: 0,
      commandRow: 0,
      commandCol: "deploy@prod:~$ ".length,
      outputRow: 2,
      outputCol: 0,
      endRow: 4,
      endCol: 0,
      exitCode: 0,
      startedAt: 1000,
      durationMs: 42,
    };
    expect(readBlockCommand(fakeTerm, block)).toBe("kubectl get pods -n production");
    expect(readBlockOutput(fakeTerm, block)).toBe("NAME          READY   STATUS\napi-0         1/1     Running");
  });
});

test.describe("e2e — OSC 7 CWD-synced SFTP jump", () => {
  test("Browse files here falls back to remote ~ when OSC 7 absent, jumps to sanitized CWD when present, and rejects invalid OSC 7", async ({
    app,
    page,
  }) => {
    await app.gotoApp();
    await app.nav("Console");
    const sessionId = await connectHost(app, page, "prod-api-01");
    await app.ptyOutput(sessionId, "Welcome to prod-api-01\r\n");

    // 1. No OSC 7 yet: Browse files here in pane toolbar opens Files at remote $HOME ("~")
    const pane = page.getByRole("tabpanel", { name: "prod-api-01" });
    await expect(pane.getByTestId("pane-cwd")).toHaveCount(0);
    await pane.getByRole("button", { name: "Browse files here" }).click();

    await expect(page.getByRole("heading", { level: 1, name: "Files" })).toBeVisible();
    await expect
      .poll(async () => {
        const calls = (await app.ipcCalls("list_remote_directory")) as Array<{
          connectionName: string;
          remotePath: string;
        }>;
        return calls[calls.length - 1];
      })
      .toEqual({ connectionName: "prod-api-01", remotePath: "~" });

    // 2. Return to Console, emit valid OSC 7, then malicious/malformed OSC 7 payloads
    await app.nav("Console");
    await app.ptyOutput(sessionId, osc7("file://prod-api-01/var/log/nginx"));
    await expect(pane.getByTestId("pane-cwd")).toHaveText("/var/log/nginx");

    // Malformed, traversal, and control-character payloads must be silently rejected
    await app.ptyOutput(sessionId, osc7("file://prod-api-01/var/../etc/passwd"));
    await app.ptyOutput(sessionId, osc7("file://prod-api-01/tmp/evil%0arm"));
    await app.ptyOutput(sessionId, osc7("file://prod-api-01/tmp/null%00byte"));
    await app.ptyOutput(sessionId, osc7("http://prod-api-01/etc"));
    await app.ptyOutput(sessionId, osc7("relative/path"));
    await expect(pane.getByTestId("pane-cwd")).toHaveText("/var/log/nginx");

    // 3. Toolbar "Browse files here" now jumps directly to /var/log/nginx
    await app.clearIpc();
    await pane.getByRole("button", { name: "Browse files here" }).click();
    await expect(page.getByRole("heading", { level: 1, name: "Files" })).toBeVisible();
    await expect
      .poll(async () => {
        const calls = (await app.ipcCalls("list_remote_directory")) as Array<{
          connectionName: string;
          remotePath: string;
        }>;
        return calls[calls.length - 1];
      })
      .toEqual({ connectionName: "prod-api-01", remotePath: "/var/log/nginx" });

    // 4. Context menu "Browse files here" jumps to /var/log/nginx
    await app.nav("Console");
    await app.clearIpc();
    await pane.locator(".xterm").click({ button: "right" });
    const menu = page.locator('[role="menu"][aria-label="Terminal actions"]');
    await expect(menu).toBeVisible();
    await menu.getByRole("menuitem", { name: "Browse files here" }).click();
    await expect(page.getByRole("heading", { level: 1, name: "Files" })).toBeVisible();
    await expect
      .poll(async () => {
        const calls = (await app.ipcCalls("list_remote_directory")) as Array<{
          connectionName: string;
          remotePath: string;
        }>;
        return calls[calls.length - 1];
      })
      .toEqual({ connectionName: "prod-api-01", remotePath: "/var/log/nginx" });

    // 5. Command Palette "Browse files here" shows host:cwd and jumps to /var/log/nginx
    await app.nav("Console");
    await app.clearIpc();
    await page.keyboard.press("Control+Shift+P");
    const palette = page.getByRole("dialog", { name: "Command palette" });
    await expect(palette).toBeVisible();
    await palette.getByRole("combobox").fill("Browse files here");
    const option = palette.getByRole("option", { name: /Browse files here/ });
    await expect(option).toContainText("prod-api-01:/var/log/nginx");
    await option.click();
    await expect(page.getByRole("heading", { level: 1, name: "Files" })).toBeVisible();
    await expect
      .poll(async () => {
        const calls = (await app.ipcCalls("list_remote_directory")) as Array<{
          connectionName: string;
          remotePath: string;
        }>;
        return calls[calls.length - 1];
      })
      .toEqual({ connectionName: "prod-api-01", remotePath: "/var/log/nginx" });
  });
});

test.describe("e2e — OSC 133 command blocks, actions, and silent degradation", () => {
  test("degrades silently on shells without OSC 133", async ({ app, page }) => {
    await app.gotoApp();
    await app.nav("Console");
    const sessionId = await connectHost(app, page, "prod-api-01");
    await app.ptyOutput(sessionId, "deploy@prod:~$ ls\r\nREADME.md\r\n");

    const pane = page.getByRole("tabpanel", { name: "prod-api-01" });
    await expect(pane.getByRole("button", { name: "Copy last command" })).toHaveCount(0);
    await expect(pane.getByRole("button", { name: "Copy last output" })).toHaveCount(0);
    await expect(pane.getByRole("button", { name: "Save last command as snippet" })).toHaveCount(0);

    await pane.locator(".xterm").click({ button: "right" });
    const menu = page.locator('[role="menu"][aria-label="Terminal actions"]');
    await expect(menu).toBeVisible();
    await expect(menu.getByRole("menuitem", { name: "Copy last command" })).toHaveCount(0);
    await expect(menu.getByRole("menuitem", { name: "Copy last output" })).toHaveCount(0);
    await expect(menu.getByRole("menuitem", { name: "Save last command as snippet" })).toHaveCount(0);
    await page.keyboard.press("Escape");

    // Alt+Up / Alt+Down passes through silently with no page errors
    await pane.locator(".xterm").click();
    await page.keyboard.press("Alt+ArrowUp");
    await page.keyboard.press("Alt+ArrowDown");
    await app.expectNoPageErrors();
  });

  test("captures OSC 133 A/B/C/D blocks, copies command/output, dispatches bssh:prefill-snippet, and navigates with Alt+Up/Down", async ({
    app,
    page,
  }) => {
    await app.gotoApp();
    await app.nav("Console");
    const sessionId = await connectHost(app, page, "prod-api-01");
    const pane = page.getByRole("tabpanel", { name: "prod-api-01" });
    await expect(pane.locator(".xterm")).toBeVisible();

    // Emit command #1 with enough output lines to push scrollback well above the 900px viewport
    const fillerLines = Array.from({ length: 120 }, (_, i) => `log-line-${i + 1}`).join("\r\n");
    await app.ptyOutput(
      sessionId,
      `${osc133("A")}deploy@prod:~$ ${osc133("B")}journalctl -n 45\r\n${osc133("C")}${fillerLines}\r\n${osc133("D;0")}`,
    );

    // Emit command #2 (latest completed block) + idle prompt #3
    await app.ptyOutput(
      sessionId,
      `${osc133("A")}deploy@prod:~$ ${osc133("B")}uname -a\r\n${osc133("C")}Linux prod-api-01 6.8.0-generic\r\n${osc133("D;0")}` +
        `${osc133("A")}deploy@prod:~$ ${osc133("B")}`,
    );

    // Toolbar block actions appear once OSC 133 blocks exist
    await expect(pane.getByRole("button", { name: "Copy last command" })).toBeVisible();
    await expect(pane.getByRole("button", { name: "Copy last output" })).toBeVisible();
    await expect(pane.getByRole("button", { name: "Save last command as snippet" })).toBeVisible();

    // 1. Copy last command via context menu -> writes exact command without prompt
    await app.clearIpc();
    await pane.locator(".xterm").click({ button: "right" });
    const menu = page.locator('[role="menu"][aria-label="Terminal actions"]');
    await expect(menu).toBeVisible();
    await menu.getByRole("menuitem", { name: "Copy last command" }).click();
    await expect
      .poll(async () => app.ipcCalls("write_clipboard_text"))
      .toContainEqual({ text: "uname -a" });

    // 2. Copy last output via context menu -> writes exact output
    await app.clearIpc();
    await pane.locator(".xterm").click({ button: "right" });
    await expect(menu).toBeVisible();
    await menu.getByRole("menuitem", { name: "Copy last output" }).click();
    await expect(menu).toBeHidden();
    await expect
      .poll(async () => app.ipcCalls("write_clipboard_text"))
      .toContainEqual({ text: "Linux prod-api-01 6.8.0-generic" });

    // 3. Save last command as snippet dispatches `bssh:prefill-snippet` with `{ body }`
    await page.evaluate((evName) => {
      (window as unknown as { __CAPTURED_SNIPPETS?: unknown[] }).__CAPTURED_SNIPPETS = [];
      window.addEventListener(evName, (e: Event) => {
        const ce = e as CustomEvent<{ body: string }>;
        (window as unknown as { __CAPTURED_SNIPPETS: unknown[] }).__CAPTURED_SNIPPETS.push(ce.detail);
      });
    }, SNIPPET_PREFILL_EVENT);

    await pane.getByRole("button", { name: "Save last command as snippet" }).click();
    await expect
      .poll(() =>
        page.evaluate(() => (window as unknown as { __CAPTURED_SNIPPETS?: unknown[] }).__CAPTURED_SNIPPETS),
      )
      .toEqual([{ body: "uname -a" }]);

    // 4. Alt+Up scrolls xterm viewport up to earlier command blocks; Alt+Down returns to bottom
    const readScrollOffset = () =>
      pane.locator(".xterm").evaluate((el) => {
        const slider = el.querySelector<HTMLElement>(".xterm-scrollable-element > .scrollbar.vertical > .slider");
        if (slider) return Number.parseFloat(slider.style.top || "0");
        const vp = el.querySelector<HTMLElement>(".xterm-viewport");
        return vp ? vp.scrollTop : 0;
      });

    await expect.poll(readScrollOffset).toBeGreaterThan(0);
    const bottomOffset = await readScrollOffset();

    await pane.locator(".xterm").click();
    await page.keyboard.press("Alt+ArrowUp"); // newest block (uname -a)
    await page.keyboard.press("Alt+ArrowUp"); // earlier block (journalctl at row 0)

    await expect.poll(readScrollOffset).toBeLessThan(bottomOffset);

    await page.keyboard.press("Alt+ArrowDown"); // back to uname -a
    await page.keyboard.press("Alt+ArrowDown"); // back to live bottom
    await expect.poll(readScrollOffset).toBeGreaterThanOrEqual(bottomOffset - 2);
  });
});
