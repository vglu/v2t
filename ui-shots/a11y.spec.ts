/**
 * Accessibility checks (card 107): `npm run check:a11y`.
 *
 * - axe (WCAG 2 A/AA + best practice) on every screen of `screens.ts`: no serious or critical
 *   violation. Exceptions are listed in `EXCEPTIONS`, each with the reason.
 * - axe `color-contrast` on a spread of screens in all four looks at 375 and 800.
 * - headings h1–h3 without a gap, `lang` of `<html>`, `aria-modal` only on a real modal window.
 * - reduced motion: no transform animation, no transition longer than 0.01 s.
 * Token pairs (non-text contrast) are in `src/styles/tokens.contrast.test.ts`.
 */
import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";
import { readFileSync } from "node:fs";
import { baseSettings, screens } from "./screens";
import { installTauriMock } from "./tauriMock";

/** A rule that is not held against a screen, with the reason. Nothing is silenced silently. */
const EXCEPTIONS: Array<{ rule: string; screen?: RegExp; why: string }> = [];

const looks = [
  { theme: "light", skin: "paper" },
  { theme: "light", skin: "studio" },
  { theme: "dark", skin: "paper" },
  { theme: "dark", skin: "studio" },
] as const;
const sizes = [
  { width: 800, height: 600 },
  { width: 375, height: 800 },
];
/** Screens that between them show every kind of surface, text and notice. */
const SPREAD = [
  "home", "add-files", "add-skipped", "add-summary", "records", "sheet", "record-error", "result-short",
  "result-copied", "summary-ready", "summary-incomplete", "consent", "service-failed", "setup",
  "settings-simple", "settings-advanced", "settings-save-failed", "settings-found", "settings-rest-port-taken",
  "help", "wizard", "prefs", "error-details", "proc-download", "proc-partial", "first-run",
];

async function open(page: Page, name: string, look: (typeof looks)[number], size: (typeof sizes)[number], language = "en") {
  const screen = screens[name];
  const settings = baseSettings({ uiLanguage: language as "en", uiTheme: look.theme, uiSkin: look.skin });
  await page.setViewportSize(size);
  await page.emulateMedia({ reducedMotion: "reduce", colorScheme: look.theme });
  await installTauriMock(page, screen.state(settings));
  await screen.before?.(page, settings);
  await page.goto("/");
  const words = JSON.parse(readFileSync(`src/locales/${language}/common.json`, "utf8"));
  await expect(page.getByTestId("open-preferences-header")).toHaveText(words.preferences.open);
  await expect(page.locator("html")).toHaveAttribute("data-mode", look.theme);
  await screen.open?.(page);
  await page.waitForTimeout(300);
}

const TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa", "best-practice"];

async function scan(page: Page, only?: string[]) {
  const builder = only ? new AxeBuilder({ page }).withRules(only) : new AxeBuilder({ page }).withTags(TAGS);
  const result = await builder.analyze();
  const found = new Map<string, string>();
  for (const v of result.violations) {
    if (v.impact !== "serious" && v.impact !== "critical") continue;
    for (const n of v.nodes) found.set(`${v.id}|${n.target.join(" ")}`, `${v.id} (${v.impact}): ${n.target.join(" ")}`);
  }
  return found;
}

/**
 * A control is held against the screen only if it fails at the top of every scroll box AND at the
 * end of it. Where the pinned row covers a control at the top, the user scrolls (the control is
 * reachable and fully visible there); axe sees only one scroll position at a time.
 */
async function violations(page: Page, name: string, only?: string[]) {
  const top = await scan(page, only);
  let kept = [...top];
  if (kept.length > 0) {
    await page.evaluate(() => {
      for (const el of document.querySelectorAll("*")) {
        if (el.scrollHeight > el.clientHeight + 1 && getComputedStyle(el).overflowY !== "visible") el.scrollTop = el.scrollHeight;
      }
    });
    await page.waitForTimeout(200);
    const end = await scan(page, only);
    kept = kept.filter(([key]) => end.has(key));
  }
  return kept
    .filter(([key]) => {
      const rule = key.split("|")[0];
      return !EXCEPTIONS.some((e) => e.rule === rule && (!e.screen || e.screen.test(name)));
    })
    .map(([, line]) => line);
}

for (const name of Object.keys(screens)) {
  const own = screens[name].skins ?? ["paper", "studio"];
  test(`axe--${name}`, async ({ page }) => {
    test.setTimeout(90_000);
    const look = looks.find((l) => own.includes(l.skin) && l.theme === "light")!;
    await open(page, name, look, sizes[0]);
    const found = await violations(page, name);
    expect(found, found.join("\n")).toEqual([]);
  });

  test(`structure--${name}`, async ({ page }) => {
    test.setTimeout(90_000);
    const look = looks.find((l) => own.includes(l.skin) && l.theme === "light")!;
    await open(page, name, look, sizes[1], "ru");
    const found = await page.evaluate(() => {
      const out: string[] = [];
      const lang = document.documentElement.lang;
      if (lang !== "ru") out.push(`lang of <html> is "${lang}", the interface is ru`);
      // The headings of what is on top: a modal window, else the page.
      const modal = [...document.querySelectorAll('[aria-modal="true"]')].find((el) => el.checkVisibility());
      const levels = [...(modal ?? document.body).querySelectorAll("h1, h2, h3, h4, h5, h6, [role=heading]")]
        .filter((h) => h.checkVisibility())
        .map((h) => Number(h.tagName.slice(1)) || Number(h.getAttribute("aria-level")));
      let last = modal ? 1 : 0;
      for (const level of levels) {
        if (level > last + 1) out.push(`heading jumps from h${last} to h${level}`);
        last = level;
      }
      if (!modal && levels[0] !== 1) out.push(`the first heading is h${levels[0]}, not h1`);
      if (!modal && levels.filter((l) => l === 1).length > 1) out.push("more than one h1");
      // aria-modal only where the rest of the page really is out of reach.
      for (const el of document.querySelectorAll('[aria-modal="true"]')) {
        if (!el.checkVisibility()) continue;
        const box = el.getBoundingClientRect();
        const side = innerWidth >= 760 && el.matches(".feed");
        if (side || box.width < 1) out.push(`aria-modal on ${el.className} that is not modal at ${innerWidth}px`);
      }
      return out;
    });
    expect(found, found.join("\n")).toEqual([]);
  });
}

for (const look of looks) {
  for (const size of sizes) {
    for (const name of SPREAD) {
      if (screens[name].skins && !screens[name].skins!.includes(look.skin)) continue;
      test(`contrast--${name}--${look.theme}-${look.skin}--${size.width}`, async ({ page }) => {
        test.setTimeout(90_000);
        await open(page, name, look, size);
        const found = await violations(page, name, ["color-contrast"]);
        expect(found, found.join("\n")).toEqual([]);
      });
    }
  }
}

test("reduced motion: no transform animation, no transition longer than 0.01 s", async ({ page }) => {
  test.setTimeout(240_000);
  const bad = new Set<string>();
  for (const name of ["home", "add-files", "records", "sheet", "record-done", "proc-download", "result-copied", "consent", "settings-simple", "help", "wizard", "summary-ready"]) {
    await open(page, name, looks[0], sizes[1]);
    const found = await page.evaluate(() => {
      const out: string[] = [];
      const secs = (v: string) => v.split(",").map((s) => (s.trim().endsWith("ms") ? parseFloat(s) / 1000 : parseFloat(s) || 0));
      for (const el of document.querySelectorAll("*")) {
        const s = getComputedStyle(el);
        const label = `${el.tagName.toLowerCase()}.${String(el.className).split(" ")[0]}`;
        const names = s.animationName.split(",").map((n) => n.trim());
        const dur = secs(s.animationDuration);
        names.forEach((n, i) => {
          if (n !== "none" && (dur[i % dur.length] > 0.01 || s.animationIterationCount === "infinite")) {
            out.push(`${label}: animation ${n} ${dur[i % dur.length]}s`);
          }
        });
        const tdur = secs(s.transitionDuration);
        const props = s.transitionProperty.split(",").map((p) => p.trim());
        props.forEach((p, i) => {
          if (tdur[i % tdur.length] > 0.01) out.push(`${label}: transition ${p} ${tdur[i % tdur.length]}s`);
        });
      }
      for (const a of document.getAnimations()) {
        const t = a.effect?.getComputedTiming();
        if (t && Number(t.duration) > 10) out.push(`running animation ${(a as CSSAnimation).animationName ?? ""} ${t.duration}ms`);
      }
      return out;
    });
    for (const line of found) bad.add(line);
  }
  expect([...bad], [...bad].join("\n")).toEqual([]);
});
