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
import { otherLanguages, otherScreens } from "./matrix";
import { baseSettings, screens } from "./screens";
import { installTauriMock } from "./tauriMock";

/**
 * Pseudo-locale (card 108): `npm run check:responsive:pseudo`. Every word on the screen is made 40%
 * longer in the page itself (a second look at English), so no string reaches the app's build.
 */
const PSEUDO = process.env.V2T_PSEUDO === "1";
const PSEUDO_SCRIPT = `(() => {
  const longer = (s) => s.replace(/[A-Za-z\\u0400-\\u04FF]{2,}/g, (w) => w + w[w.length - 1].repeat(Math.ceil(w.length * 0.4)));
  const mark = new WeakMap();
  const fix = (n) => {
    if (n.nodeType !== 3 || mark.get(n) === n.data || !n.data.trim()) return;
    if (n.parentElement && n.parentElement.closest("script, style, code, pre")) return;
    const next = longer(n.data);
    mark.set(n, next);
    n.data = next;
  };
  const walk = (root) => {
    const it = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    for (let n = it.nextNode(); n; n = it.nextNode()) fix(n);
  };
  new MutationObserver((list) => {
    for (const m of list) {
      if (m.type === "characterData") fix(m.target);
      else m.addedNodes.forEach((n) => (n.nodeType === 3 ? fix(n) : walk(n)));
    }
  }).observe(document, { subtree: true, childList: true, characterData: true });
  walk(document.body);
})();`;

const widths = [360, 375, 600, 759, 760, 800, 1024, 1440, 1600];
const heights = [600, 660, 900];
/** The least window of `tauri.conf.json`, and the small phone-like window of the card. */
const extra = [
  { width: 360, height: 560 },
  { width: 360, height: 640 },
];
const sizes = [...widths.flatMap((width) => heights.map((height) => ({ width, height }))), ...extra];
/** The work area of a 1280×720 screen at 150%: the taskbar takes the rest of 480. */
const scaled = { width: 853, height: 440 };
const languages = ["en", "ru", "uk"] as const;
/** Card 109: de, es, fr, pl, pt are checked on the main screens only, not on all of them. */
const everyLanguage = [...languages, ...otherLanguages] as const;
type Language = (typeof everyLanguage)[number];
const languagesOf = (name: string): readonly Language[] => (otherScreens.includes(name) ? everyLanguage : languages);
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
/**
 * Every screen of `screens.ts` is checked, a new one too. A screen that cannot be
 * checked at all is named here with the reason.
 */
const NOT_CHECKED: Record<string, string> = {};

/** What is the main action, by the name of the screen; a new screen needs a primary button. */
const MAIN: Array<[RegExp, string[] | null]> = [
  // The overlay of a drag covers the screen: there is nothing to press.
  [/^add-drag$/, null],
  [/^(proc-download|proc-parts|proc-playlist|error-gpu)$/, STOP],
  [/^(proc-batch|records|queue|sheet|feed-empty)$/, FEED],
  // `components-*` is a section of the settings. Its own main action is checked below, where the
  // person lands, not at the top of the page.
  [/^(settings-.*|signin-.*|send-consents|components-.*)$/, SETTINGS],
  [/^help(-.*)?$/, HELP],
  [/^(record-error|error-.*)$/, RETRY],
];

/** What has just been said and is read together with the buttons. */
const SAID: Record<string, string> = {
  consent: ".modal-outcome",
  "consent-recognition": ".modal-outcome",
  "consent-images": ".modal-outcome",
  "service-failed": ".service-error",
};

/** Screens that are a place in a long page: the contact sheet leaves them where they were brought. */
const PLACED = /^(settings-.*|signin-.*|send-consents|components-.*|result-long-end|summary-place)$/;

const ADD = /^(home|first-run|add-(?!drag).*)$/;

const cases: Case[] = Object.keys(screens)
  .filter((name) => !(name in NOT_CHECKED))
  .map((name) => {
    const rule = MAIN.find(([pattern]) => pattern.test(name));
    return { name, main: rule ? rule[1] : PRIMARY, add: ADD.test(name), said: SAID[name] };
  });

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
        found.add(`${name(el)} is narrower than its words «${(el.textContent ?? "").trim().slice(0, 40)}»`);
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

/** What is wrong with the arrangement of the page: cut controls, squeezed areas, extra rows. */
function arrangement(page: Page): Promise<string[]> {
  return page.evaluate(() => {
    const found = new Set<string>();
    const name = (el: Element) => {
      const cls = typeof el.className === "string" && el.className ? `.${el.className.split(" ")[0]}` : "";
      return `${el.tagName.toLowerCase()}${cls}`;
    };
    const seen = (el: Element | null): el is HTMLElement => {
      if (!el || !el.checkVisibility({ visibilityProperty: true, opacityProperty: true })) return false;
      const box = el.getBoundingClientRect();
      return box.width > 1 && box.height > 1;
    };
    const scrolls = (el: Element) => /auto|scroll/.test(getComputedStyle(el).overflowY);
    for (const el of document.querySelectorAll<HTMLElement>("body *")) {
      if (!seen(el) || el.closest("svg, .sr-only") || el.scrollHeight <= el.clientHeight + 1) continue;
      const overflow = getComputedStyle(el).overflowY;
      // A button or a field cut from above or below by a box that does not scroll.
      if (overflow === "hidden" || overflow === "clip") {
        const edge = el.getBoundingClientRect();
        for (const control of el.querySelectorAll("button, a[href], input, select, textarea")) {
          if (!seen(control) || control.closest(".sr-only")) continue;
          let inner = control.parentElement;
          while (inner && inner !== el && !scrolls(inner)) inner = inner.parentElement;
          if (inner !== el) continue;
          const box = control.getBoundingClientRect();
          if (box.bottom > edge.bottom + 1 || box.top < edge.top - 1) {
            found.add(`${name(el)} cuts a control from above or below`);
          }
        }
      }
      // A part with headings that scrolls by itself is not a slit.
      if (scrolls(el) && el.querySelector("h2, h3") && el.clientHeight < Math.floor(innerHeight * 0.4)) {
        found.add(`${name(el)} scrolls in less than 40% of the window`);
      }
    }
    const feed = document.querySelector(".feed");
    const main = document.querySelector(".shell-main");
    if (innerWidth >= 760 && seen(feed) && seen(main)) {
      const [left, right] = [feed.getBoundingClientRect(), main.getBoundingClientRect()];
      if (left.right > right.left + 1) found.add("the records are not beside the screen");
      if (innerWidth < 900 && right.width < 480) found.add("the screen beside the records is narrower than 480px");
    }
    // One way back from the settings, not two.
    const current = document.querySelector('[data-testid="open-preferences-header"][aria-current="page"]');
    if (innerWidth < 760 && seen(current) && seen(document.querySelector(".settings-head"))) {
      found.add("the settings button of the header stands beside Back");
    }
    return [...found];
  });
}

const settle = (page: Page) =>
  page.evaluate(
    () => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => done(null)))),
  );

async function openScreen(page: Page, name: string, language: Language) {
  const screen = screens[name];
  const settings = baseSettings({ uiLanguage: language, uiTheme: "light", uiSkin: "paper" });
  await page.emulateMedia({ reducedMotion: "reduce", colorScheme: "light" });
  await installTauriMock(page, screen.state(settings));
  await screen.before?.(page, settings);
  await page.goto("/");
  const words = JSON.parse(readFileSync(`src/locales/${language}/common.json`, "utf8"));
  await expect(page.getByTestId("open-preferences-header")).toHaveText(words.preferences.open);
  await screen.open?.(page);
  // After the screen is brought up (its steps find buttons by name), the words are made longer.
  if (PSEUDO) await page.evaluate(PSEUDO_SCRIPT);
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
    const problems = [...(await sideways(page)), ...(await arrangement(page))];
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
async function saidInSight(page: Page, name: string, selector: string, language: Language) {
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

const unknown = [...Object.keys(NOT_CHECKED), ...Object.keys(SAID)].filter((name) => !(name in screens));
if (unknown.length) throw new Error(`Unknown screen: ${unknown.join(", ")}`);

/** Opens a screen in a window that has its size already, and leaves the scroll as it lands. */
async function at(
  page: Page,
  name: string,
  size: { width: number; height: number },
  language: Language = "ru",
) {
  await page.setViewportSize(size);
  await openScreen(page, name, language);
}

const box = (page: Page, selector: string) =>
  page.locator(selector).first().evaluate((el) => {
    const { top, bottom, left, right, width, height } = el.getBoundingClientRect();
    return { top, bottom, left, right, width, height };
  });

const phone = { width: 360, height: 600 };

test("the least window fits a 720p screen at 150%", () => {
  const config = JSON.parse(readFileSync("src-tauri/tauri.conf.json", "utf8"));
  expect(config.app.windows[0].minHeight).toBeLessThanOrEqual(480);
});

for (const language of PSEUDO ? [] : languages) {
  test(`home--${language}: where the sound goes takes one line`, async ({ page }) => {
    await at(page, "home", phone, language);
    const line = page.getByTestId("send-line");
    await expect(line).toBeVisible();
    expect((await line.boundingBox())!.height).toBeLessThanOrEqual(20);
  });

  test(`home--${language}: "Summary" keeps a short hint`, async ({ page }) => {
    await at(page, "home", phone, language);
    await expect(page.locator(".scenario-short")).toBeVisible();
  });

  test(`add-files--${language}: the start button stands where it stands when empty`, async ({ browser, baseURL }) => {
    for (const size of [phone, { width: 360, height: 800 }, { width: 800, height: 600 }, { width: 1024, height: 600 }]) {
      const places: Array<{ bottom: number; right: number }> = [];
      for (const name of ["home", "add-files"]) {
        const context = await browser.newContext({ viewport: size, baseURL });
        const page = await context.newPage();
        await openScreen(page, name, language);
        const { bottom, right } = await box(page, ".add-screen .motion-button--start");
        places.push({ bottom, right });
        await context.close();
      }
      const where = `${size.width}x${size.height}: ${JSON.stringify(places)}`;
      expect(Math.abs(places[0].bottom - places[1].bottom), where).toBeLessThanOrEqual(2);
      expect(Math.abs(places[0].right - places[1].right), where).toBeLessThanOrEqual(2);
    }
  });

  test(`home--${language}: files and folder share a row`, async ({ page }) => {
    await at(page, "home", phone, language);
    const files = await box(page, ".choose-files button:nth-of-type(1)");
    const folder = await box(page, ".choose-files button:nth-of-type(2)");
    expect(Math.abs(files.top - folder.top)).toBeLessThanOrEqual(1);
    expect(Math.abs(files.width - folder.width)).toBeLessThanOrEqual(1);
  });

  test(`result-long--${language}: open and show in folder are in sight`, async ({ page }) => {
    await at(page, "result-long", phone, language);
    const second = await box(page, ".result-actions button:nth-of-type(3)");
    expect(second.bottom).toBeLessThanOrEqual(phone.height);
  });

  test(`components-arrival--${language}: the download button is in sight where one lands`, async ({ browser, baseURL }) => {
    for (const size of [phone, { width: 360, height: 560 }, { width: 800, height: 600 }, scaled]) {
      const context = await browser.newContext({ viewport: size, baseURL });
      const page = await context.newPage();
      await openScreen(page, "components-arrival", language);
      expect(await mainInSight(page, [".components-needed"]), `${size.width}x${size.height}`).toBeNull();
      await context.close();
    }
  });

  for (const name of ["proc-parts", "proc-refused"]) {
    test(`${name}--${language}: removing weighs less than the way on`, async ({ page }) => {
      await at(page, name, phone, language);
      const style = await page.locator(".record-remove button").evaluate((el) => {
        const s = getComputedStyle(el);
        return { border: s.borderTopColor, line: s.textDecorationLine };
      });
      expect(style).toEqual({ border: "rgba(0, 0, 0, 0)", line: "underline" });
    });
  }

  for (const name of ["consent", "consent-recognition", "consent-images"]) {
    test(`${name}--${language}: what a refusal does is above the buttons`, async ({ page }) => {
      for (const size of [phone, { width: 360, height: 560 }]) {
        await at(page, name, size, language);
        const note = await box(page, ".modal-outcome");
        const buttons = await box(page, ".modal-foot .modal-actions");
        expect(note.bottom).toBeLessThanOrEqual(buttons.top + 1);
        // Where it goes and what goes is on the first screen.
        const facts = await box(page, ".consent-send");
        const foot = await box(page, ".modal-foot");
        expect(facts.bottom).toBeLessThanOrEqual(foot.top + 1);
      }
    });
  }
}

for (const item of PSEUDO ? [] : cases) {
  for (const language of languagesOf(item.name)) {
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
      if (!PLACED.test(item.name)) await toTop(page);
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

/** Pseudo-locale: English with every word 40% longer, at 360, 800 and 853×440 at 150%. */
const pseudoCases = PSEUDO
  ? Object.keys(screens).map((name) => {
      const rule = MAIN.find(([pattern]) => pattern.test(name));
      return { name, main: rule ? rule[1] : PRIMARY, add: ADD.test(name) } as Case;
    })
  : [];
for (const item of pseudoCases) {
  test(`${item.name}--pseudo`, async ({ browser, baseURL }) => {
    test.setTimeout(120_000);
    const problems: string[] = [];
    const windows = [
      { size: { width: 360, height: 600 }, factor: 1 },
      { size: { width: 800, height: 600 }, factor: 1 },
      { size: scaled, factor: 1.5 },
    ];
    for (const { size, factor } of windows) {
      const context = await browser.newContext({ viewport: size, deviceScaleFactor: factor, baseURL });
      const page = await context.newPage();
      await openScreen(page, item.name, "en");
      problems.push(...(await checkSizes(page, item, [size])));
      await context.close();
    }
    expect(problems, problems.join("\n")).toEqual([]);
  });
}

/**
 * The "⋯" of a feed row lies on its row, and its list lies over the rows below it. Sideways
 * checks above see neither: the button once fell under its row and the list under the next one.
 */
for (const size of [{ width: 375, height: 800 }, { width: 806, height: 600 }, { width: 1280, height: 800 }]) {
  test(`feed row menu--${size.width}`, async ({ page }) => {
    await page.setViewportSize(size);
    await installTauriMock(page, screens["feed"].state(baseSettings({ uiLanguage: "en" })));
    await page.goto("/");
    await screens["feed"].open?.(page);

    const item = page.locator('[data-record="f-today"]');
    const row = item.locator("xpath=..");
    await item.hover();
    const rowBox = (await row.boundingBox())!;
    const itemBox = (await item.boundingBox())!;
    expect(rowBox.height, "the row is as high as its record, nothing is under it").toBeLessThanOrEqual(itemBox.height + 1);

    await row.locator(".feed-row-menu > button").click();
    const entries = row.locator(".result-menu-list button");
    await expect(entries).toHaveCount(2);
    for (const entry of await entries.all()) {
      await entry.scrollIntoViewIfNeeded();
      const onTop = await entry.evaluate((el) => {
        const box = el.getBoundingClientRect();
        // Three points across the entry: a neighbour's text may cover only a part of it.
        return [0.15, 0.5, 0.85].every((x) =>
          el.contains(document.elementFromPoint(box.left + box.width * x, box.top + box.height / 2)),
        );
      });
      expect(onTop, "no other row is drawn over the menu").toBe(true);
    }
  });
}

/** In a wide window the list stands under its head, not to the left of it. */
for (const name of ["components-ready", "settings-group-result"].filter((n) => n in screens)) {
  test(`head over its list--${name}`, async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 750 });
    await installTauriMock(page, screens[name].state(baseSettings({ uiLanguage: "en" })));
    await page.goto("/");
    await screens[name].open?.(page);
    const head = (await page.locator(".settings-head").boundingBox())!;
    const block = (await page.locator(".settings-screen .settings-group").first().boundingBox())!;
    expect(Math.abs(head.x - block.x)).toBeLessThanOrEqual(1);
  });
}
