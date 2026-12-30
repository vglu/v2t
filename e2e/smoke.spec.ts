import { expect, test } from "@playwright/test";

test("home shows app heading and queue workspace", async ({ page }) => {
  await page.goto("/");
  await expect(
    page.getByRole("heading", { level: 1, name: "Video to Text" }),
  ).toBeVisible();
  await expect(
    // No settings outside Tauri: the defaults are not those of a new install.
    page.getByRole("heading", { name: "Nothing here yet. Add your first video or sound" }),
  ).toBeVisible();
  await expect(page.getByTestId("drop-zone")).toBeVisible();
  await expect(page.getByTestId("stop-queue")).toHaveCount(0);
});

test("queue: add URL and start (browser shows error without Tauri)", async ({
  page,
}) => {
  await page.goto("/");
  await page.getByTestId("url-input").fill("https://youtube.com/watch?v=demo");
  await page.getByTestId("batch-language-select").selectOption("uk");
  await page.getByTestId("add-urls").click();
  await expect(page.getByTestId("queue-row")).toHaveCount(1);
  // The row has two buttons: the record itself and its actions.
  await page.getByTestId("queue-row").locator("button.feed-item").click();
  await expect(page.locator(".queue-language-select")).toHaveValue("uk");
  // Outside the app nothing is installed: the reason, not a pale button.
  await expect(page.getByTestId("not-ready").first()).toBeAttached();
  await expect(page.getByTestId("start-queue")).toHaveCount(0);
});

test("the header opens the settings screen", async ({ page }) => {
  await page.goto("/");
  await page.getByTestId("open-preferences-header").click();
  await expect(page.getByRole("heading", { name: "Settings", exact: true })).toBeVisible();
  await expect(page.getByTestId("queue-panel")).toBeHidden();
  await page.getByTestId("settings-back").click();
  await expect(page.getByTestId("drop-zone")).toBeVisible();
});

