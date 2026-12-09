/**
 * Card 110: a newcomer on empty data reaches the work without a setup wizard.
 *
 * What would fail if the wizard came back: the first test opens the app with settings that never
 * finished a setup (`onboardingCompleted: false`, no results folder) and needs the whole way to
 * "Get text" without any dialog — a wizard that opens by itself, or one that blocks the start,
 * breaks it. The second test fails when Help gets a way into a wizard again, the third when the
 * settings screen gets a way into the old window.
 */
import { expect, test } from "@playwright/test";
import { baseSettings, screens } from "../ui-shots/screens";
import { installTauriMock } from "../ui-shots/tauriMock";

const invoked = (page: import("@playwright/test").Page) =>
  page.evaluate(() => (window as unknown as { __invoked: string[] }).__invoked);

test("a newcomer on empty settings adds a link, presses Get text and the download starts", async ({
  page,
}) => {
  await page.setViewportSize({ width: 800, height: 600 });
  const shot = screens["first-run"];
  // Empty: no results folder, the setup never finished.
  const state = shot.state(
    baseSettings({ uiLanguage: "en", outputDir: null, onboardingCompleted: false }),
  );
  state.replies.default_documents_dir = "C:\\Users\\demo\\Documents";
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
  const start = page.getByTestId("start-queue");
  await expect(start).toHaveText(/Get text/);
  await start.click();

  await expect.poll(() => invoked(page)).toContain("acquire_media_item");
  await expect(page.getByTestId("onboarding-wizard")).toHaveCount(0);
  await expect(page.getByRole("dialog")).toHaveCount(0);
});

test("the help has no button that opens a wizard", async ({ page }) => {
  await page.setViewportSize({ width: 800, height: 600 });
  const shot = screens["first-run"];
  await installTauriMock(page, shot.state(baseSettings({ uiLanguage: "en" })));
  await page.goto("/");
  await shot.open?.(page);

  await page.getByTestId("open-help").click();
  await expect(page.getByRole("dialog")).toBeVisible();
  // The way to the settings is there; a way to a wizard is not.
  await expect(page.getByTestId("help-open-preferences")).toBeVisible();
  await expect(page.getByTestId("help-open-setup")).toHaveCount(0);
  await expect(page.getByTestId("onboarding-wizard")).toHaveCount(0);
  await expect(page.getByRole("button", { name: /setup guide|wizard|setup assistant/i })).toHaveCount(0);
});

test("the settings screen has no way into the old window", async ({ page }) => {
  await page.goto("/");
  await page.getByTestId("open-preferences-header").click();
  await page.getByTestId("settings-advanced-toggle").click();
  await expect(page.getByTestId("settings-open-old")).toHaveCount(0);
});
