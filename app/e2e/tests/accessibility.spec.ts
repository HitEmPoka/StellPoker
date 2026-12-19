import axe from "axe-core";
import { expect, test, type Page } from "@playwright/test";

type AxeViolation = {
  id: string;
  impact: string | null;
  help: string;
  nodes: Array<{ html: string; target: string[] }>;
};

async function expectNoSeriousA11yViolations(page: Page, surface: string) {
  await page.addScriptTag({ content: axe.source });

  const violations = await page.evaluate(async () => {
    const axeApi = (
      window as unknown as {
        axe?: {
          run: () => Promise<{ violations: AxeViolation[] }>;
        };
      }
    ).axe;

    if (!axeApi) throw new Error("axe-core was not injected");
    return axeApi.run().then((result) => result.violations);
  });

  const blocking = violations.filter(
    (violation) => violation.impact === "critical" || violation.impact === "serious",
  );

  expect(
    blocking,
    `${surface} has blocking accessibility violations:\n${blocking
      .map((violation) => `${violation.id}: ${violation.help}`)
      .join("\n")}`,
  ).toEqual([]);
}

test.describe("axe accessibility gate", () => {
  test("lobby has no critical or serious violations", async ({ page }) => {
    await page.goto("/");
    await page.getByText("CLICK ANYWHERE TO START").click();
    await expect(page.getByText("CONNECT FREIGHTER")).toBeVisible();

    await expectNoSeriousA11yViolations(page, "lobby");
  });

  test("table has no critical or serious violations", async ({ page }) => {
    await page.goto("/table/0?mode=single");
    await expect(page.getByRole("heading", { name: "TABLE #0" })).toBeVisible();

    await expectNoSeriousA11yViolations(page, "table");
  });

  test("settings has no critical or serious violations", async ({ page }) => {
    await page.goto("/table/0?mode=single");
    await expect(page.getByRole("heading", { name: "TABLE #0" })).toBeVisible();
    await page.getByRole("button", { name: "Settings" }).click();
    await expect(page.getByRole("dialog")).toBeVisible();

    await expectNoSeriousA11yViolations(page, "settings");
  });
});
