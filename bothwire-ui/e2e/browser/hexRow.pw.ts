// A full row of the hex view: jsdom cannot tell that its end is cut off (gh #393).
import { expect, test } from "@playwright/test";
import type { MockSeed } from "../../src/devMocks";

test("a full row shows all sixteen characters between two bars", async ({ page }) => {
  await page.setViewportSize({ width: 1720, height: 720 });
  const seed: MockSeed = {
    settings: { show_hex: true } as MockSeed["settings"],
    responses: {
      hex_dump: {
        entries: [
          {
            direction: "RX",
            offset: 0,
            hex: "30 31 32 33 34 35 36 37 38 39 41 42 43 44 45 46",
            ascii: "|0123456789ABCDEF|",
            timestamp: 1700000000,
          },
        ],
        total_entries: 1,
        rx_bytes: 16,
        tx_bytes: 0,
      },
    },
  };
  await page.addInitScript((s) => {
    (window as unknown as { __BOTHWIRE_MOCK_SEED__: unknown }).__BOTHWIRE_MOCK_SEED__ = s;
  }, seed);
  await page.goto("/?fixture=serial");
  const text = page.getByTestId("hex-ascii").first();
  await expect(text).toHaveText("|0123456789ABCDEF|");
  expect(await text.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
});
