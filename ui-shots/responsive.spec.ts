/**
 * Layout from 360 to 1600 (card 106): `npm run check:responsive`.
 *
 * Separate from the matrix of `screens.spec.ts`: a screen is loaded once per language, in one
 * palette, and the window is resized. At every size: nothing scrolls or is cut sideways; an
 * ellipsis has a `title`; in a low window the main action is on the screen before any scrolling,
 * and the wave and the "drop files" words of the add screen are still there.
 *
 * Also one contact sheet per screen (ru, every width) in `.scratch/screens/responsive/`.
 */
import { expect, test, type Page } from "@playwright/test";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { baseSettings, screens } from "./screens";
import { installTauriMock } from "./tauriMock";

const widths = [360, 375, 600, 759, 760, 800, 1024, 1440, 1600];
const heights = [600, 660, 900];
/** The least window of `tauri.conf.json`, and the small phone-like window of the card. */
const extra = [
  { width: 360, height: 560 },
  { width: 360, height: 640 },
];
const sizes = [...widths.flatMap((width) => heights.map((height) => ({ width, height }))), ...extra];
/** Windows at 150% on a 1280×720 screen. */
const scaled = { width: 853, height: 480 };
const languages = ["en", "ru", "uk"] as const;
const LOW = 660;
const out = path.join(".scratch", "screens", "responsive");

/** The main action: the first of these that is on the screen counts. */
const PRIMARY = ["button.primary", "button.result-copy"];
const STOP = [".record-stop button"];
const SETTINGS = [".settings-head button"];
const HELP = ['[data-testid="help-close"]'];
const FEED = [".feed--open .feed-new", ".feed--open .feed-empty button", ...PRIMARY];
/** A failed record: its way on is "Retry" inside the record, whatever the queue offers below. */
const RETRY = [".record-problem button", ...PRIMARY];

type Case = {
  name: string;
  main: string[] | null;
  add?: boolean;
  /** What has just been said and must not lie under a pinned row: in sight as the screen opens. */
  said?: string;
};
const group = (main: string[] | null, names: string[], add = false): Case[] =>
  names.map((name) => ({ name, main, add }));

const cases: Case[] = [
  ...group(PRIMARY, ["home", "first-run", "add-files", "add-skipped", "add-summary", "add-playlist"], true),
  ...group(PRIMARY, ["add-missing", "setup"], true),
  // The overlay of a drag covers the screen: there is nothing to press.
  ...group(null, ["add-drag"]),
  ...group(STOP, ["proc-download", "proc-parts", "proc-playlist", "error-gpu"]),
  ...group(PRIMARY, ["proc-stopped", "proc-partial", "proc-refused"]),
  ...group(FEED, ["proc-batch", "records", "queue", "sheet", "feed-empty"]),
  ...group(PRIMARY, ["record-done", "record-stopped", "record-reused"]),
  ...group(RETRY, ["record-error"]),
  ...group(PRIMARY, ["result-short", "result-long", "result-cloud", "result-missing", "result-subtitles"]),
  ...group(PRIMARY, ["summary-ready", "summary-parts", "summary-failed", "summary-not-configured"]),
  ...group(PRIMARY, ["summary-incomplete"]),
  ...group(SETTINGS, [
    "settings-simple",
    "settings-advanced",
    "settings-group-recognition",
    "settings-group-result",
    "settings-group-summary",
    "settings-group-download",
    "settings-group-speakers",
    "settings-group-images",
    "settings-rest-off",
    "settings-rest-on",
    "settings-rest-port-taken",
    "settings-log",
    "settings-save-failed",
    "signin-found",
    "signin-locked",
    "send-consents",
  ]),
  ...group(HELP, ["help", "help-files", "help-trouble"]),
  // What a refusal does is read together with the buttons.
  ...["consent", "consent-recognition", "consent-images"].map((name) => ({
    name,
    main: PRIMARY,
    said: ".modal-outcome",
  })),
  ...group(PRIMARY, ["clear"]),
  ...group(PRIMARY, ["service-choice", "service-key"]),
  { name: "service-failed", main: PRIMARY, said: ".service-error" },
  ...group(PRIMARY, [
    "error-network",
    "error-bad-key",
    "error-component-missing",
    "error-no-folder",
    "error-botcheck",
    "error-unknown",
    "error-details",
    "error-no-speech",
    "error-result-unreadable",
    "error-settings-unread",
    "error-queue-unread",
  ]),
];

/** What is wrong with the width of the page as it stands. */
function sideways(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    const found = new Set<string>();
    const name = (el: Element) => {
      const cls = typeof el.className === "string" && el.className ? `.${el.className.split(" ")[0]}` : "";
      return `${el.tagName.toLowerCase()}${cls}`;
    };
    if (document.documentElement.scrollWidth > innerWidth) found.add("the page scrolls sideways");
    // From 760px the feed is beside the screen, even if it was opened as a sheet before.
    const scope =
      [...document.querySelectorAll('[aria-modal="true"], dialog[open]')].find(
        (el) => innerWidth < 760 || !el.matches(".feed"),
      ) ?? document.body;
    for (const el of scope.querySelectorAll<HTMLElement>("*")) {
      if (el.closest("svg, option, .sr-only")) continue;
      if (!el.checkVisibility({ visibilityProperty: true, opacityProperty: true })) continue;
      const box = el.getBoundingClientRect();
      if (box.width <= 1 || box.height <= 1) continue;
      const style = getComputedStyle(el);
      const field = el.matches("input, textarea, select, progress");
      const titled = el.closest("[title]") !== null;
      const text = Boolean(el.textContent?.trim());
      const wider = el.clientWidth > 0 && el.scrollWidth > el.clientWidth + 1;
      if (!field && wider) {
        if (style.overflowX === "auto" || style.overflowX === "scroll") {
          found.add(`${name(el)} scrolls sideways`);
        } else if (style.overflowX !== "visible" && text) {
          if (style.textOverflow !== "ellipsis") found.add(`${name(el)} is cut sideways`);
          else if (!titled) found.add(`${name(el)} ends in an ellipsis with no title`);
        }
      }
      // Words that spill out of their own control.
      if (el.matches("button, label, summary, a") && wider && style.overflowX === "visible") {
        found.add(`${name(el)} is narrower than its words`);
      }
      // Lines cut off by a clamp are an ellipsis too.
      if (style.webkitLineClamp !== "none" && el.scrollHeight > el.clientHeight + 1 && !titled) {
        found.add(`${name(el)} clamps its lines with no title`);
      }
      const control = el.matches("button, input, select, textarea, summary");
      const words = [...el.childNodes].some((n) => n.nodeType === 3 && n.textContent?.trim());
      if ((control || words) && (box.right > innerWidth + 1 || box.left < -1)) {
        let held = false;
        for (let e = el.parentElement; e && e !== document.body; e = e.parentElement) {
          const edge = e.getBoundingClientRect();
          if (getComputedStyle(e).overflowX !== "visible" && edge.right <= innerWidth + 1) held = true;
        }
        // The closed sheet of records waits below the window, not beside it.
        if (!held) found.add(`${name(el)} is past the side of the window`);
      }
    }
    return [...found];
  });
}

const toTop = (page: Page) =>
  page.evaluate(() => {
    for (const el of document.querySelectorAll("*")) if (el.scrollTop) el.scrollTop = 0;
    scrollTo(0, 0);
  });

/** Whether one of the main actions is wholly on the screen and can be pressed there. */
function mainInSight(page: Page, selectors: string[]): Promise<string | null> {
  return page.evaluate((list) => {
    const scope =
      [...document.querySelectorAll('[aria-modal="true"], dialog[open]')].find(
        (el) => innerWidth < 760 || !el.matches(".feed"),
      ) ?? document.body;
    let nearest = "there is no main action";
    for (const selector of list) {
      for (const el of scope.querySelectorAll(selector)) {
        if (!el.checkVisibility({ visibilityProperty: true, opacityProperty: true })) continue;
        const box = el.getBoundingClientRect();
        const text = (el.textContent ?? "").trim().slice(0, 30);
        const inside =
          box.top >= -1 && box.left >= -1 && box.bottom <= innerHeight + 1 && box.right <= innerWidth + 1;
        const hit = (x: number, y: number) => {
          const top = document.elementFromPoint(x, y);
          return top !== null && (el === top || el.contains(top));
        };
        const x = box.left + box.width / 2;
        if (inside && hit(x, box.top + 3) && hit(x, box.bottom - 3)) return null;
        nearest = `the main action «${text}» is not in sight without scrolling`;
      }
    }
    return nearest;
  }, selectors);
}

/** The wave and "drop files here" of the add screen shrink in a low window, they do not vanish. */
function addScreenParts(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    const gone: string[] = [];
    const parts = [
      [".add-screen .queue-intro .wave", "the wave is gone"],
      [".add-screen .drop-zone strong", "the words to drop files are gone"],
    ];
    for (const [selector, message] of parts) {
      const el = document.querySelector(selector);
      if (!el || el.closest("[hidden]")) continue;
      const box = el.getBoundingClientRect();
      if (!el.checkVisibility() || box.height < 8) gone.push(message);
    }
    return gone;
  });
}

const settle = (page: Page) =>
  page.evaluate(
    () => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => done(null)))),
  );

async function openScreen(page: Page, name: string, language: (typeof languages)[number]) {
  const screen = screens[name];
  const settings = baseSettings({ uiLanguage: language, uiTheme: "light", uiSkin: "paper" });
  await page.emulateMedia({ reducedMotion: "reduce", colorScheme: "light" });
  await installTauriMock(page, screen.state(settings));
  await screen.before?.(page, settings);
  await page.goto("/");
  const words = JSON.parse(readFileSync(`src/locales/${language}/common.json`, "utf8"));
  await expect(page.getByTestId("open-preferences-header")).toHaveText(words.preferences.open);
  await screen.open?.(page);
  await page.waitForTimeout(300);
}

async function checkSizes(page: Page, item: Case, list: Array<{ width: number; height: number }>) {
  const found = new Map<string, string[]>();
  for (const size of list) {
    await page.setViewportSize(size);
    await settle(page);
    // The sheet of records slides: let it arrive.
    await page.waitForTimeout(60);
    await toTop(page);
    await settle(page);
    const problems = await sideways(page);
    const low = size.height <= LOW;
    if (low && item.main) {
      const missed = await mainInSight(page, item.main);
      if (missed) problems.push(missed);
    }
    if (item.add) problems.push(...(await addScreenParts(page)));
    for (const problem of problems) {
      found.set(problem, [...(found.get(problem) ?? []), `${size.width}x${size.height}`]);
    }
  }
  return [...found].map(([problem, at]) => `${problem} @ ${at.join(" ")}`);
}

/** The window is of this size when the thing is said: where it lands is what the person sees. */
async function saidInSight(page: Page, name: string, selector: string, language: (typeof languages)[number]) {
  await page.setViewportSize({ width: 800, height: 600 });
  await openScreen(page, name, language);
  const hidden = await page.locator(selector).evaluate((el) => {
    const box = el.getBoundingClientRect();
    const seen = (y: number) => {
      const top = document.elementFromPoint(box.left + 4, y);
      return top !== null && (el === top || el.contains(top));
    };
    return !(seen(box.top + 3) && seen(box.bottom - 3));
  });
  expect(hidden, `${selector} is not in sight at 800x600`).toBe(false);
}

const unknown = cases.filter((item) => !(item.name in screens)).map((item) => item.name);
if (unknown.length) throw new Error(`Unknown screen: ${unknown.join(", ")}`);

for (const item of cases) {
  for (const language of languages) {
    test(`${item.name}--${language}`, async ({ page }) => {
      test.setTimeout(120_000);
      await page.setViewportSize({ width: 375, height: 800 });
      await openScreen(page, item.name, language);
      const problems = await checkSizes(page, item, sizes);
      expect(problems, problems.join("\n")).toEqual([]);
    });

    test(`${item.name}--${language}--scale150`, async ({ browser, baseURL }) => {
      const context = await browser.newContext({ viewport: scaled, deviceScaleFactor: 1.5, baseURL });
      const page = await context.newPage();
      await openScreen(page, item.name, language);
      const problems = await checkSizes(page, item, [scaled]);
      await context.close();
      expect(problems, problems.join("\n")).toEqual([]);
    });
  }

  const { said } = item;
  if (said) {
    for (const language of languages) {
      test(`${item.name}--${language}--said`, ({ page }) => saidInSight(page, item.name, said, language));
    }
  }

  test(`${item.name}--sheet-of-widths`, async ({ page }) => {
    test.setTimeout(120_000);
    await page.setViewportSize({ width: 375, height: 800 });
    await openScreen(page, item.name, "ru");
    const shots: Array<{ width: number; data: string }> = [];
    for (const width of widths) {
      await page.setViewportSize({ width, height: 600 });
      await settle(page);
      await page.waitForTimeout(60);
      // A block of the settings is the screen: it stays where it was brought.
      if (item.main !== SETTINGS) await toTop(page);
      await settle(page);
      shots.push({ width, data: (await page.screenshot()).toString("base64") });
    }
    const figures = shots.map(
      ({ width, data }) =>
        `<figure><figcaption>${width}×600</figcaption>` +
        `<img width="${width / 2}" src="data:image/png;base64,${data}"></figure>`,
    );
    await page.setViewportSize({ width: 1700, height: 400 });
    await page.setContent(
      "<style>body{margin:12px;background:#777;font:14px sans-serif;display:flex;flex-wrap:wrap;" +
        "gap:12px;align-items:flex-start}figure{margin:0}figcaption{color:#fff;margin-bottom:4px}" +
        "img{display:block}h1{width:100%;margin:0;color:#fff;font-size:18px}</style>" +
        `<h1>${item.name} (ru)</h1>${figures.join("")}`,
    );
    mkdirSync(out, { recursive: true });
    writeFileSync(path.join(out, `${item.name}.png`), await page.screenshot({ fullPage: true }));
  });
}
