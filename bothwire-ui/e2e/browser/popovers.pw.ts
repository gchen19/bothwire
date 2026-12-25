// How the toolbar popovers behave in a real browser, in the smallest window we
// support (gh #359). Placing them outside the toolbar must not cost what they
// already did: focus in on open and back on Escape, Tab order, outside clicks.
import { expect, test } from "@playwright/test";
import { boot } from "./app";

test.use({ viewport: { width: 800, height: 600 } });

for (const { trigger, panel, first } of [
  { trigger: "toolbar-overflow", panel: "toolbar-overflow-panel", first: "font-size-decrease" },
  { trigger: "macro-toggle", panel: "macro-list", first: "edit-macros-btn" },
]) {
  test(`${trigger} works from the keyboard`, async ({ page }) => {
    await boot(page, "serial");
    await page.getByTestId(trigger).focus();
    await page.keyboard.press("Enter");
    await expect(page.getByTestId(panel)).toBeInViewport({ ratio: 1 });
    await expect(page.getByTestId(first)).toBeFocused();
    await page.keyboard.press("Tab");
    expect(await page.getByTestId(panel).evaluate((p) => p.contains(document.activeElement))).toBe(true);
    await page.keyboard.press("Escape");
    await expect(page.getByTestId(panel)).toBeHidden();
    await expect(page.getByTestId(trigger)).toBeFocused();
  });

  test(`${trigger} closes on an outside click, which still lands`, async ({ page }) => {
    await boot(page, "serial");
    await page.getByTestId(trigger).click();
    await expect(page.getByTestId(panel)).toBeVisible();
    const hex = page.getByTestId("hex-view-toggle");
    await hex.click();
    await expect(page.getByTestId(panel)).toBeHidden();
    await expect(hex).toHaveAttribute("aria-pressed", "true");
  });
}

test("a macro can be run from the popover, and the popover follows its button", async ({ page }) => {
  await boot(page, "serial");
  await page.getByTestId("macro-toggle").click();
  await page.getByTestId("run-macro-btn").last().click();
  await expect(page.getByTestId("macro-list")).toBeVisible();

  // Widening the window moves the button: the toolbar takes controls back.
  const left = (id: string) =>
    page.getByTestId(id).evaluate((el) => Math.round(el.getBoundingClientRect().left));
  const before = await left("macro-toggle");
  await page.setViewportSize({ width: 1400, height: 900 });
  await expect.poll(() => left("macro-toggle")).not.toBe(before);
  await expect.poll(async () => (await left("macro-list")) - (await left("macro-toggle"))).toBe(0);
});

test("a popover taller than the window scrolls inside it", async ({ page }) => {
  await boot(page, "serial");
  await page.setViewportSize({ width: 800, height: 130 });
  await page.getByTestId("toolbar-overflow").click();
  await expect(page.getByTestId("toolbar-overflow-panel")).toBeInViewport({ ratio: 1 });
  await page.getByTestId("toolbar-overflow-panel").hover();
  await page.mouse.wheel(0, 500);
  await expect(page.getByTestId("transfer-btn")).toBeInViewport({ ratio: 1 });
});

test("a switched-on control in the ⋯ menu keeps its fill, which its text colour needs", async ({ page }) => {
  await boot(page, "serial");
  await page.getByTestId("script-toggle").click();
  await page.getByTestId("script-overflow").click();
  const toggle = page.getByTestId("script-log-toggle");
  await expect(toggle).toHaveAttribute("aria-pressed", "true");
  const accent = await page.evaluate(() => {
    const probe = document.body.appendChild(document.createElement("i"));
    probe.style.background = "var(--accent)";
    return getComputedStyle(probe).backgroundColor;
  });
  await expect(toggle).toHaveCSS("background-color", accent);
  await toggle.hover();
  // Longer than the transition, so that the fill it had before cannot pass.
  await page.waitForTimeout(300);
  await expect(toggle).toHaveCSS("background-color", accent);
});
