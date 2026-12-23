// The box that says how a file transfer ended (gh #412). The endings that need a word
// stay until they are closed, so they must fit and be closable at every window size.
import { expect, test } from "@playwright/test";
import { boot, unreachable } from "./app";

const sent = { protocol: "xmodem", direction: "send", bytes_transferred: 48231, total_bytes: 48231 };
const ENDINGS = [
  { ...sent, state: { status: "Unconfirmed" }, text: "Sent, not confirmed by the device" },
  {
    ...sent,
    protocol: "ymodem",
    direction: "receive",
    state: { status: "Complete" },
    more_files: true,
    text: "Only the first was saved.",
  },
];

for (const size of [
  { width: 800, height: 600 },
  { width: 1400, height: 900 },
]) {
  for (const { text, ...ending } of ENDINGS) {
    test(`${size.width}x${size.height}: ${text}`, async ({ page }) => {
      await page.setViewportSize(size);
      await boot(page, "serial");
      await page.evaluate((payload) => {
        const mock = (window as unknown as { bothwireMock: { emit(e: string, p: unknown): void } }).bothwireMock;
        mock.emit("transfer-progress", payload);
      }, { block_number: 0, total_blocks: null, file_name: "firmware.bin", more_files: false, ...ending });
      const box = page.getByTestId("transfer-progress");
      await expect(box.getByText(text)).toBeInViewport({ ratio: 1 });
      const close = box.getByRole("button", { name: "Close" });
      expect(await close.evaluate(unreachable)).toBeNull();
      await close.click();
      await expect(box).toBeHidden();
    });
  }
}
