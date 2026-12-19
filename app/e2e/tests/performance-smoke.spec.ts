import { expect, test } from "@playwright/test";

const WALLET_ADDR = "GDEPOSITSOMERANDOMSTELLARADDRESS1234567890";
const SMOKE_BUDGET_MS = 20_000;
const DOM_CONTENT_LOADED_BUDGET_MS = 5_000;

test.describe("frontend performance smoke", () => {
  test("lobby reaches the connected menu within the smoke budget", async ({ page }) => {
    test.setTimeout(60_000);
    const startedAt = Date.now();

    await page.addInitScript((address: string) => {
      (window as any).freighterApi = {
        getAddress: () => Promise.resolve(address),
        getPublicKey: () => Promise.resolve(address),
        requestAccess: () => Promise.resolve(),
        setAllowed: () => Promise.resolve(),
        signMessage: (message: string) => Promise.resolve("0x" + btoa(message)),
      };
    }, WALLET_ADDR);

    await page.goto("/", { waitUntil: "domcontentloaded" });
    await page.getByText("CLICK ANYWHERE TO START").click();
    await page.getByText("CONNECT FREIGHTER").click();
    await expect(page.getByText("MAIN MENU")).toBeVisible();

    const timings = await page.evaluate(() => {
      const navigation = performance.getEntriesByType("navigation")[0] as
        | PerformanceNavigationTiming
        | undefined;
      return {
        domContentLoaded: navigation?.domContentLoadedEventEnd ?? 0,
        menuReady: performance.now(),
      };
    });

    expect(Date.now() - startedAt).toBeLessThan(SMOKE_BUDGET_MS);
    expect(timings.domContentLoaded).toBeLessThan(DOM_CONTENT_LOADED_BUDGET_MS);
  });
});
