// The folder of a shell in its tab and in the sessions pane (gh #445): whether it
// can be read is a matter of layout, which jsdom does not have.
import { expect, test, type Locator, type Page } from "@playwright/test";
import type { MockSeed } from "../../src/devMocks";

const LONG = "/home/ann/projects/a-product/firmware/src";
const LONG_NAME = "/home/ann/a-folder-with-a-name-that-is-longer-than-any-tab";

const shell = (id: string, path: string) => ({
  id,
  sessionType: "shell",
  port: "Local Shell",
  baud: 0,
  connected: true,
  folder: { path, label: path.replace("/home/ann", "~") },
});
const SESSIONS = [
  shell("one", LONG),
  shell("two", LONG_NAME),
  { ...shell("ssh", LONG), sessionType: "ssh", port: "ann@build-server" },
  { ...shell("plain", LONG), sessionType: "ssh", port: "ann@build-server", folder: undefined },
];

async function open(page: Page, settings: object, sessions: MockSeed["sessions"] = SESSIONS) {
  const seed: MockSeed = { sessions, settings: settings as MockSeed["settings"] };
  await page.addInitScript((s) => {
    (window as unknown as { __BOTHWIRE_MOCK_SEED__: unknown }).__BOTHWIRE_MOCK_SEED__ = s;
  }, seed);
  await page.goto("/?fixture=serial");
}

const hidden = (l: Locator) => l.evaluate((el) => el.scrollWidth - el.clientWidth);
const width = (l: Locator) => l.evaluate((el) => el.getBoundingClientRect().width);

for (const mode of ["dark", "light"]) {
  test(`tabs, ${mode}`, async ({ page }) => {
    await page.setViewportSize({ width: 800, height: 600 });
    await open(page, { layout: "tabs", mode });

    const one = page.getByTestId("tab-one").locator(".tab-folder");
    // How much fits depends on the font of the system.
    await expect(one).toHaveText(/^…(\/a-product)?\/firmware\/src$/);
    expect(await hidden(one)).toBe(0);

    // Its start can be read, and it does not push the close button out.
    const two = page.getByTestId("tab-two");
    await expect(two.locator(".tab-folder")).toHaveText(/^…\/a-folder/);
    expect(await width(two)).toBeLessThanOrEqual(200);
    await two.hover();
    await two.getByRole("button").click({ trial: true });

    // The host has as much room as without a folder.
    const host = page.getByTestId("tab-ssh").getByText("ann@build-server");
    const alone = page.getByTestId("tab-plain").getByText("ann@build-server");
    expect(await width(host)).toBe(await width(alone));
    expect(await hidden(page.getByTestId("tab-ssh").locator(".tab-folder"))).toBe(0);
  });

  for (const sidebar_width of [160, 220, 400]) {
    test(`sessions pane at ${sidebar_width}px, ${mode}`, async ({ page }) => {
      await page.setViewportSize({ width: 1200, height: 600 });
      await open(page, { layout: "sidebar", mode, sidebar_width });
      const title = page.getByTestId("sidebar-session-one").locator(".session-port");
      await expect(title).toHaveText(/\/src$/);
      expect(await hidden(title)).toBe(0);
      const second = page.getByTestId("sidebar-session-ssh").locator(".session-baud");
      await expect(second).toHaveText(/\/src$/);
      expect(await hidden(second)).toBe(0);

      const rows = page.locator(".sidebar-session");
      const heights = await rows.evaluateAll((els) => els.map((el) => el.clientHeight));
      expect(new Set(heights).size, `row heights ${heights}`).toBe(1);
    });
  }
}

// Characters differ in width, and the mark of a session that a client uses takes room.
for (const layout of ["tabs", "sidebar"]) {
  test(`the last folder is whole whatever it is written in, ${layout}`, async ({ page }) => {
    await page.setViewportSize({ width: 1600, height: 600 });
    const paths = [
      "/home/ann/WORK/COMMON/MW_HW",
      "/home/ann/文档资料/固件工程/源代码目录",
      "/home/ann/projects/abc/firmware/src123",
      "/home/ann/projects/abcdefgh/firmware",
    ];
    const sessions = paths.flatMap((path, i) => [
      shell(`s${i}`, path),
      { ...shell(`used${i}`, path), clientCount: 1 },
    ]);
    await open(page, { layout }, sessions);
    const labels = page.locator(layout === "tabs" ? ".tab-folder" : ".session-port");
    await expect(labels).toHaveCount(sessions.length);
    await expect(page.locator(".session-driven")).toHaveCount(paths.length);
    for (const [i, label] of (await labels.all()).entries()) {
      const last = paths[Math.floor(i / 2)].split("/").pop() ?? "";
      expect(await label.textContent()).toMatch(new RegExp(`/${last}$`));
      expect(await hidden(label), `${await label.textContent()} is cut`).toBe(0);
    }
  });
}

test("OSC 7 in the terminal's output changes the tab", async ({ page }) => {
  await open(page, { layout: "tabs" });
  await page.getByTestId("tab-two").waitFor();
  await page.evaluate(() => {
    const mock = (window as unknown as { bothwireMock: { rx(data: string, id: string): void } })
      .bothwireMock;
    mock.rx("\x1b]7;file://web/srv/My%20Site\x07$ ", "two");
  });
  const tab = page.getByTestId("tab-two");
  await expect(tab.locator(".tab-folder")).toHaveText("/srv/My Site");
  await expect(tab).toHaveAttribute("title", "Local Shell — web:/srv/My Site");
});
