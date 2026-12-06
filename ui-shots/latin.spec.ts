/**
 * Card 108: `npm run check:latin`. Every screen of `screens.ts` is opened in ru and uk; no word
 * in Latin letters stands in the text, the titles or the labels, except the names and tokens of
 * `latinAllowed.ts`. What comes from the person's own files and from the system (names of records,
 * the text of a result, the "Details" of an error) is not the program's wording and is left out.
 */
import { expect, test, type Page } from "@playwright/test";
import { readFileSync } from "node:fs";
import { isLatinAllowed, stripAllowedPhrases } from "./latinAllowed";
import { baseSettings, screens } from "./screens";
import { installTauriMock } from "./tauriMock";

const languages = ["ru", "uk"] as const;

/** The person's own words and the system's: not ours to translate. */
const THEIRS = [
  ".result-text",
  ".result-body",
  ".record-title",
  ".feed-title",
  ".feed-source",
  ".record-source",
  ".source-name",
  ".log-line",
  ".log-region",
  "pre",
  "code",
  "kbd",
  "[data-theirs]",
  "[class*='error-detail']",
  "[class*='details'] pre",
  ".brand-name",
  "h1",
].join(",");

async function openScreen(page: Page, name: string, language: (typeof languages)[number]) {
  const screen = screens[name];
  const settings = baseSettings({ uiLanguage: language, uiTheme: "light", uiSkin: "paper" });
  await page.setViewportSize({ width: 800, height: 600 });
  await page.emulateMedia({ reducedMotion: "reduce", colorScheme: "light" });
  await installTauriMock(page, screen.state(settings));
  await screen.before?.(page, settings);
  await page.goto("/");
  const words = JSON.parse(readFileSync(`src/locales/${language}/common.json`, "utf8"));
  await expect(page.getByTestId("open-preferences-header")).toHaveText(words.preferences.open);
  await screen.open?.(page);
  await page.waitForTimeout(250);
}

/** The words of the program on the screen: text nodes and the attributes a person reads or hears. */
function wordsOfScreen(page: Page, skip: string): Promise<string[]> {
  return page.evaluate((theirs) => {
    const out: string[] = [];
    const skipped = (el: Element | null) => el !== null && el.closest(theirs) !== null;
    const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    for (let n = walker.nextNode(); n; n = walker.nextNode()) {
      const el = n.parentElement;
      if (!el || skipped(el) || el.closest("script, style, svg, option")) continue;
      if (n.textContent?.trim()) out.push(n.textContent);
    }
    for (const el of document.querySelectorAll("[title], [aria-label], [placeholder], [alt]")) {
      if (skipped(el)) continue;
      for (const attr of ["title", "aria-label", "placeholder", "alt"]) {
        const v = el.getAttribute(attr);
        if (v && attr !== "placeholder") out.push(v);
      }
    }
    return out;
  }, skip);
}

/** What the mock's person typed or named (a playlist title, a line that is no link), quoted in a sentence. */
const FIXTURE_DATA = ["Reels of the week", "just some words"];

const WORD =/[A-Za-z][A-Za-z0-9.+_-]*[A-Za-z0-9]|[A-Za-z]{2,}/g;

for (const name of Object.keys(screens)) {
  for (const language of languages) {
    test(`${name}--${language}: no English words`, async ({ page }) => {
      await openScreen(page, name, language);
      const texts = await wordsOfScreen(page, THEIRS);
      const found = new Set<string>();
      // A text with no Cyrillic at all is the person's or the system's (a title, a file name, the
      // detail of an error): the program's own words always have some. Where such a text is
      // quoted inside a sentence («Remove …»), it is cut out of the sentence too.
      const theirs = [...new Set(texts.map((t) => t.trim()).filter((t) => t.length >= 8 && !/[А-Яа-яІіЇїЄєҐґ]/.test(t)))]
        .sort((a, b) => b.length - a.length);
      for (const original of texts) {
        if (!/[А-Яа-яІіЇїЄєҐґ]/.test(original)) continue;
        let text = original;
        for (const own of [...theirs, ...FIXTURE_DATA]) text = text.split(own).join(" ");
        text = text.replace(/\{[a-z_]+\}/g, " ");
        // Paths, addresses and file names are the person's and the system's.
        const clean = stripAllowedPhrases(text)
          .replace(/Video to Text/g, " ")
          .replace(/https?:\/\/\S+/g, " ")
          .replace(/[A-Za-z]:\\\S*|\S*[\\/]\S*|\S+\.[A-Za-z0-9]{2,5}\b/g, " ");
        for (const w of clean.match(WORD) ?? []) {
          if (!isLatinAllowed(w)) found.add(`${w} (in «${text.trim().slice(0, 60)}»)`);
        }
      }
      expect([...found], [...found].join("\n")).toEqual([]);
    });
  }
}
