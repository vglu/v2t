/** Card 110: a newcomer on empty data reaches the work without a setup wizard. */
import { expect, test } from "@playwright/test";
import { baseSettings, screens } from "../ui-shots/screens";
import { installTauriMock } from "../ui-shots/tauriMock";

test("a newcomer adds a link and starts it, with no wizard and no old window", async ({ page }) => {
  await page.setViewportSize({ width: 800, height: 600 });
  const shot = screens["first-run"];
  const state = shot.state(baseSettings({ uiLanguage: "en" }));
  // The download never ends: the start itself is what is checked.
  state.hangs = ["acquire_media_item"];
  await installTauriMock(page, state);
  await page.goto("/");
  await shot.open?.(page);

  await expect(page.getByTestId("onboarding-wizard")).toHaveCount(0);
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(page.getByTestId("preferences-sheet")).toHaveCount(0);

  await page.getByTestId("url-input").fill("https://youtube.com/watch?v=demo");
  await page.getByTestId("add-urls").click();
  await expect(page.getByTestId("queue-row")).toHaveCount(1);
  await expect(page.getByTestId("not-ready")).toHaveCount(0);
  await page.getByTestId("start-queue").click();

  await expect
    .poll(() => page.evaluate(() => (window as unknown as { __invoked: string[] }).__invoked))
    .toContain("acquire_media_item");
  await expect(page.getByTestId("onboarding-wizard")).toHaveCount(0);
});

test("the settings screen has no way into the old window", async ({ page }) => {
  await page.goto("/");
  await page.getByTestId("open-preferences-header").click();
  await page.getByTestId("settings-advanced-toggle").click();
  await expect(page.getByTestId("settings-open-old")).toHaveCount(0);
});
