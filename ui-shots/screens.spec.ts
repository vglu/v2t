/** Photographs the chosen screens over the whole matrix and checks every picture. */
import { expect, test } from "@playwright/test";
import { mkdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { checkFocus, checkLayout } from "./checks";
import { matrix, otherLanguages, otherScreens, skipped } from "./matrix";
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

type Language = (typeof matrix.languages)[number] | (typeof otherLanguages)[number];
/** Every language over the whole matrix, and the other five in their narrow group. */
const combos: Array<{ name: string; language: Language; theme: "light" | "dark"; skin: "paper" | "studio" }> = [];
for (const name of names) {
  for (const skin of screens[name].skins ?? matrix.skins) {
    for (const language of screens[name].languages ?? matrix.languages) {
      for (const theme of matrix.themes) combos.push({ name, language, theme, skin });
    }
  }
  if (otherScreens.includes(name) && (screens[name].skins ?? matrix.skins).includes("paper")) {
    for (const language of otherLanguages) combos.push({ name, language, theme: "light", skin: "paper" });
  }
}

for (const { name, language, theme, skin } of combos) {
        for (const size of screens[name].sizes ?? matrix.sizes) {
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
