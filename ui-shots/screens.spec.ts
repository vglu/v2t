/** Photographs the chosen screens over the whole matrix and checks every picture. */
import { expect, test } from "@playwright/test";
import { mkdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { checkFocus, checkLayout } from "./checks";
import { matrix, skipped } from "./matrix";
import { baseSettings, screens } from "./screens";
import { installTauriMock } from "./tauriMock";

const asked = (process.env.SHOTS_SCREENS ?? "").split(",").filter(Boolean);
const unknown = asked.filter((name) => !(name in screens));
if (unknown.length) {
  throw new Error(`Unknown screen: ${unknown.join(", ")}. Known: ${Object.keys(screens).join(", ")}`);
}
const names = asked.length ? asked : Object.keys(screens);
const out = process.env.SHOTS_DIR || path.join(".scratch", "screens");

for (const line of skipped) {
  test.skip(`matrix: ${line}`, () => {});
}

for (const name of names) {
  for (const language of matrix.languages) {
    for (const theme of matrix.themes) {
      for (const skin of screens[name].skins ?? matrix.skins) {
        for (const size of matrix.sizes) {
          const shot = `${name}--${language}--${theme}-${skin}--${size.width}x${size.height}`;
          test(shot, async ({ page }) => {
            const screen = screens[name];
            const settings = baseSettings({
              uiLanguage: language,
              uiTheme: theme,
              uiSkin: skin,
            });
            await page.setViewportSize(size);
            await page.emulateMedia({ reducedMotion: "reduce", colorScheme: theme });
            await installTauriMock(page, screen.state(settings));
            await screen.before?.(page, settings);
            const crashes: string[] = [];
            page.on("pageerror", (error) => crashes.push(`crash: ${error.message}`));

            await page.goto("/");
            await expect(page.getByTestId("app-version")).toBeVisible();
            // The saved language is applied after the settings are read.
            const words = JSON.parse(readFileSync(`src/locales/${language}/common.json`, "utf8"));
            await expect(page.getByTestId("open-preferences-header")).toHaveText(words.preferences.open);
            await expect(page.locator("html")).toHaveAttribute("data-mode", theme);
            await expect(page.locator("html")).toHaveAttribute("data-skin", skin);
            await screen.open?.(page);
            await page.waitForTimeout(300);

            mkdirSync(path.join(out, name), { recursive: true });
            // Under a modal the page is covered: only the window itself is a picture of the screen.
            const modal = (await page.locator('[aria-modal="true"], dialog[open]').count()) > 0;
            await page.screenshot({ path: path.join(out, name, `${shot}.png`), fullPage: !modal });

            const problems = [...crashes, ...(await checkLayout(page)), ...(await checkFocus(page))];
            expect(problems, problems.join("\n")).toEqual([]);
          });
        }
      }
    }
  }
}
