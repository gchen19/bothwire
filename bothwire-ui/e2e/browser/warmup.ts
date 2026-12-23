import { chromium, type FullConfig } from "@playwright/test";

/**
 * Load the app once before the tests. On a cold cache Vite may still be
 * bundling dependencies, and it reloads the page when it finishes; that must
 * not happen in the middle of a test.
 */
export default async function warmup(config: FullConfig) {
  const browser = await chromium.launch();
  const page = await browser.newPage({ baseURL: config.projects[0].use.baseURL });
  await page.goto("/?fixture=serial");
  await page.getByTestId("toolbar-overflow").waitFor();
  await browser.close();
}
