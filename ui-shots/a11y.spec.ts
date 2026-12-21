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
  "help", "error-details", "proc-download", "proc-partial", "first-run",
  "error-fix-youtube", "error-fix-no-update",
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

/** Why a target-size finding is let go (and only that rule, only for a covered control). */
const PINNED_WHY =
  "target-size: the control is 24 px or more but the pinned row of actions covers its lower edge at the top of the scroll; scrolled, it is whole and clear";

async function scrollEverythingToEnd(page: Page) {
  await page.evaluate(() => {
    for (const el of document.querySelectorAll("*")) {
      if (el.scrollHeight > el.clientHeight + 1 && getComputedStyle(el).overflowY !== "visible") el.scrollTop = el.scrollHeight;
    }
    window.scrollTo(0, document.documentElement.scrollHeight);
  });
  await page.waitForTimeout(200);
}

/** Is the control (found by `selector`) covered, at some point of it, by the pinned row of actions? */
async function coveredByPinnedRow(page: Page, selector: string) {
  return page.evaluate((sel) => {
    const el = document.querySelector(sel);
    if (!el) return false;
    const r = el.getBoundingClientRect();
    for (const fx of [0.1, 0.5, 0.9]) {
      for (const fy of [0.1, 0.5, 0.9]) {
        const top = document.elementFromPoint(r.left + r.width * fx, r.top + r.height * fy);
        if (top && top !== el && !el.contains(top) && top.closest(".is-pinned")) return true;
      }
    }
    return false;
  }, selector);
}

/**
 * Every rule is counted over the UNION of the scroll positions: a violation at the top of the scroll
 * boxes or at the end of them is a violation. The one exception is `target-size` of a control that
 * the pinned row covers at the top (`elementFromPoint`) and that is clean once scrolled (`PINNED_WHY`).
 */
async function violations(page: Page, name: string, only?: string[]) {
  const found = await scan(page, only);
  const covered = new Set<string>();
  for (const key of found.keys()) {
    const [rule, selector] = key.split("|");
    if (rule === "target-size" && (await coveredByPinnedRow(page, selector))) covered.add(key);
  }
  await scrollEverythingToEnd(page);
  const end = await scan(page, only);
  const all = new Map([...found, ...end]);
  for (const key of covered) {
    if (!end.has(key)) {
      all.delete(key);
      test.info().annotations.push({ type: "exception", description: `${name} ${key}: ${PINNED_WHY}` });
    }
  }
  return [...all]
    .filter(([key]) => {
      const rule = key.split("|")[0];
      return !EXCEPTIONS.some((e) => e.rule === rule && (!e.screen || e.screen.test(name)));
    })
    .map(([, line]) => line);
}

test("probe: a 3:1 hint low on a long screen is caught (union of scroll positions)", async ({ page }) => {
  await page.setContent(`<!doctype html><html lang="en"><head><title>probe</title></head><body><main>
    <div style="height:200px;overflow:auto;background:#fff">
      ${"<p style='color:#000;margin:0 0 20px'>Line of text</p>".repeat(20)}
      <p style="color:#949494;margin:0">Hint at the bottom</p>
    </div></main></body></html>`);
  const found = await violations(page, "probe", ["color-contrast"]);
  expect(found.join("\n")).toContain("color-contrast");
});

test("log: a long log (Help, Diagnostics) is a named region that Tab reaches and axe finds focusable", async ({ page }) => {
  test.setTimeout(90_000);
  await open(page, "home", looks[0], sizes[0]);
  if (await page.getByTestId("open-records").isVisible()) await page.getByTestId("open-records").click();
  await page.getByTestId("open-help").click();
  await page.locator("#help-diagnostics summary").click();
  await page.evaluate(() => {
    const log = document.querySelector("#help-diagnostics .log-body")!;
    log.id = "help-log-body";
    log.textContent = Array.from({ length: 60 }, (_, i) => `line ${i}`).join("\n");
  });
  const box = await page.evaluate(() => {
    const log = document.querySelector("#help-log-body")!;
    return { scroll: log.scrollHeight, client: log.clientHeight, role: log.getAttribute("role"), name: log.getAttribute("aria-label") };
  });
  expect(box.scroll).toBeGreaterThan(180);
  expect(box.role).toBe("region");
  expect(box.name).toBeTruthy();
  const found = await scan(page, ["scrollable-region-focusable"]);
  expect([...found.values()]).toEqual([]);
  let reached = false;
  for (let i = 0; i < 60 && !reached; i++) {
    await page.keyboard.press("Tab");
    reached = await page.evaluate(() => document.activeElement?.id === "help-log-body");
  }
  expect(reached, "Tab reaches the log").toBe(true);
});

test("log: folded, it is hidden from the screen reader", async ({ page }) => {
  await open(page, "home", looks[0], sizes[0]);
  await expect(page.locator("#queue-log-body")).toHaveAttribute("aria-hidden", "true");
});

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
  for (const name of ["home", "add-files", "records", "sheet", "record-done", "proc-download", "result-copied", "consent", "settings-simple", "help", "summary-ready"]) {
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
