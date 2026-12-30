import { expect, test } from "@playwright/test";
import { baseSettings, screens } from "../ui-shots/screens";
import { installTauriMock } from "../ui-shots/tauriMock";

/** Card 128: settings, help and other languages load from their own chunks. */

test("start-up loads neither browser Whisper nor another language's catalog", async ({ page }) => {
  const scripts: string[] = [];
  page.on("request", (r) => {
    if (r.resourceType() === "script") scripts.push(new URL(r.url()).pathname);
  });
  await page.goto("/");
  await expect(page.getByRole("heading", { level: 1, name: "Video to Text" })).toBeVisible();
  await page.waitForLoadState("networkidle");
  expect(scripts.filter((s) => /transformers-/.test(s))).toEqual([]);
  // English is in the main chunk; no other catalog was fetched.
  expect(scripts.filter((s) => /\/(common|queue|readiness|shell)-/.test(s))).toEqual([]);
  // The settings texts come after the first paint with their screen: English only.
  expect(scripts.filter((s) => /\/settings-/.test(s)).length).toBeLessThanOrEqual(1);
});

test("settings opened at once after the first paint show their heading", async ({ page }) => {
  await page.goto("/");
  await page.getByTestId("open-preferences-header").click();
  await expect(page.getByRole("heading", { name: "Settings", exact: true })).toBeVisible();
  await expect(page.getByTestId("open-preferences-header")).toHaveAttribute("aria-current", "page");
  await page.getByTestId("settings-back").click();
  await expect(page.getByTestId("open-preferences-header")).toBeFocused();
});

test("help opens as a dialog with the focus on Close, and gives it back", async ({ page }) => {
  await page.goto("/");
  await page.getByTestId("open-help").click();
  await expect(page.getByRole("dialog")).toBeVisible();
  await expect(page.getByTestId("help-close")).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(page.getByTestId("open-help")).toBeFocused();
});

test("switching the language loads its catalog, help included", async ({ page }) => {
  // The language is a stored setting: without a settings store it cannot be changed.
  await installTauriMock(page, screens.home.state(baseSettings({ uiLanguage: "en" })));
  await page.goto("/");
  await page.getByTestId("open-preferences-header").click();
  await page.locator('[data-setting="uiLanguage"] select').selectOption("ru");
  await expect(page.getByTestId("open-preferences-header")).toHaveText("Настройки");
  await expect(page.locator("html")).toHaveAttribute("lang", "ru");
  await page.getByTestId("open-help").click();
  await expect(page.getByRole("dialog")).toBeVisible();
  // Russian words, not raw keys like "sections.text.title".
  await expect(page.getByRole("dialog").getByRole("heading").first()).toHaveText(/^[^a-z_.]*[А-Яа-яЁё][^_]*$/);
});
