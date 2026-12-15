/**
 * Card 156: "Separate speakers" in a real browser, on made-up data: the column beside the text,
 * its states and what it looks like. `SHOTS_DIR=<folder>` also saves pictures of the screen.
 */
import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";
import { baseSettings, screens } from "../ui-shots/screens";
import { installTauriMock } from "../ui-shots/tauriMock";

const LINES = [
  "Good morning, shall we start with the spring market?",
  "Yes. I have the list of the tables here.",
  "How many people signed up so far?",
  "Twelve, and two more will answer on Friday.",
];

const doc = {
  id: "rec-1",
  title: "Spring market planning",
  madeBy: "local",
  hasTimes: true,
  hasAudioCopy: true,
  durationMs: 40_000,
  revision: 0,
  canUndo: false,
  canRedo: false,
  speakers: [] as { id: number; ordinal: number; name: string | null }[],
  phrases: LINES.map((text, i) => ({
    id: i + 1,
    kind: "speech",
    startMs: i * 10_000,
    endMs: i * 10_000 + 8_000,
    text,
    speakerId: null as number | null,
  })),
  paragraphs: [{ phraseIds: [1, 2, 3, 4], speakerId: null as number | null, startMs: 0, endMs: 38_000 }],
};

const separated = {
  ...doc,
  revision: 1,
  canUndo: true,
  speakers: [
    { id: 1, ordinal: 1, name: null },
    { id: 2, ordinal: 2, name: null },
  ],
  phrases: doc.phrases.map((p, i) => ({ ...p, speakerId: (i % 2) + 1 })),
  paragraphs: doc.phrases.map((p, i) => ({
    phraseIds: [p.id],
    speakerId: (i % 2) + 1,
    startMs: p.startMs,
    endMs: p.endMs,
  })),
};

const item = {
  id: "done",
  kind: "file",
  source: "D:\\Video\\market.mp3",
  displayLabel: "Spring market planning",
  language: "en",
  acquire: { status: "done", attempts: 1 },
  transcribe: { status: "done", attempts: 1 },
  transcriptPath: "C:\\Out\\market.txt",
};

type Options = {
  width: number;
  height: number;
  theme?: string;
  language?: string;
  installed?: boolean;
  audio?: boolean;
};

async function open(page: Page, options: Options) {
  const { width, height, theme = "light", language = "en", installed = true, audio = true } = options;
  await page.setViewportSize({ width, height });
  const state = screens["record-done"].state({
    ...baseSettings,
    uiLanguage: language,
    uiTheme: theme as never,
    uiSkin: "studio" as never,
  });
  const speakers = {
    name: "speakers",
    installed: installed ? "2.0.4" : null,
    previous: null,
    available: "2.0.4",
    updateAvailable: false,
    compatible: true,
    busy: false,
    source: installed ? "downloaded" : null,
    activeVersion: installed ? "2.0.4" : null,
    error: null,
    sizeBytes: 66 * 1024 * 1024,
    diskBytes: 0,
    optional: true,
  };
  await installTauriMock(page, {
    replies: {
      ...state.replies,
      load_ui_queue_state: { items: [item], disk: {} },
      read_record_text: "text",
      open_record_for_item: doc.id,
      record_clipboard_text: "text",
      components_statuses: [speakers],
      models_statuses: [],
    },
  });
  await page.addInitScript(
    ({ start, after, language, theme }) => {
      Object.defineProperty(navigator, "language", { get: () => language });
      Object.defineProperty(navigator, "languages", { get: () => [language] });
      localStorage.setItem("v2t.appearance", JSON.stringify({ theme, skin: "studio" }));
      const w = window as unknown as {
        __TAURI_INTERNALS__: { invoke: (cmd: string, args?: unknown) => Promise<unknown> };
        __finish: () => void;
      };
      const real = w.__TAURI_INTERNALS__.invoke;
      let now = start;
      w.__TAURI_INTERNALS__.invoke = async (cmd, args) => {
        if (cmd === "read_record") return structuredClone(now);
        if (cmd === "separate_speakers") {
          return new Promise((resolve) => {
            w.__finish = () => resolve(1);
          });
        }
        if (cmd === "apply_record_op") {
          now = after;
          return now.revision;
        }
        return real(cmd, args);
      };
    },
    { start: audio ? doc : { ...doc, hasAudioCopy: false }, after: separated, language, theme },
  );
  await page.goto("/");
  const opener = page.getByTestId("open-records");
  await page.getByTestId("queue-row").first().waitFor({ state: "attached" });
  if (await opener.isVisible()) await opener.click();
  await page.locator(`[data-record="${item.id}"]`).click();
  await expect(page.locator("[data-block]").first()).toBeVisible();
}

async function shot(page: Page, name: string) {
  const folder = process.env.SHOTS_DIR;
  if (page.viewportSize()!.width < 640) await page.locator(".rt-speakers").scrollIntoViewIfNeeded();
  if (folder) await page.screenshot({ path: `${folder}/${name}.png` });
}

/** The column of speakers itself: names, roles and contrast, in the theme shown. */
const accessible = async (page: Page) =>
  expect((await new AxeBuilder({ page }).include(".rt-speakers").analyze()).violations).toEqual([]);

const fits = async (page: Page) =>
  expect(
    await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth),
  ).toBeLessThanOrEqual(0);

for (const [width, height, language, theme] of [
  [1280, 800, "en", "light"],
  [800, 600, "ru", "dark"],
  [360, 720, "de", "light"],
] as const) {
  test(`${width}×${height} ${language}: offer, progress, speakers`, async ({ page }) => {
    await open(page, { width, height, language, theme });
    const panel = page.locator(".rt-speakers");
    await expect(panel).toBeVisible();
    await fits(page);
    await accessible(page);
    await shot(page, `speakers-offer-${width}-${language}`);

    await panel.getByRole("spinbutton").fill("2");
    await panel.getByRole("button").first().click();
    await expect(panel.getByRole("progressbar")).toBeVisible();
    await page.waitForFunction(() =>
      (window as unknown as { __listening: (event: string) => boolean }).__listening("speakers-progress"),
    );
    await page.evaluate(() =>
      (window as unknown as { __emit: (e: string, p: unknown) => void }).__emit("speakers-progress", {
        recordId: "rec-1",
        percent: 40,
      }),
    );
    await expect(panel).toContainText("40%");
    await fits(page);
    await accessible(page);
    await shot(page, `speakers-running-${width}-${language}`);

    await page.evaluate(() => (window as unknown as { __finish: () => void }).__finish());
    await expect(page.locator("[data-block]")).toHaveCount(4);
    await expect(page.locator(".rt-who strong").first()).toBeVisible();
    await fits(page);
    await accessible(page);
    await shot(page, `speakers-done-${width}-${language}`);
  });
}

test("without the component the press offers to install it", async ({ page }) => {
  await open(page, { width: 1280, height: 800, installed: false });
  const panel = page.locator(".rt-speakers");
  await panel.getByRole("button", { name: "Separate speakers" }).click();
  await expect(panel).toContainText("66 MB");
  await expect(panel.getByRole("button", { name: "Install" })).toBeVisible();
  await accessible(page);
  await shot(page, "speakers-install-1280-en");
});

test("without the record's audio the reason is said", async ({ page }) => {
  await open(page, { width: 1280, height: 800, audio: false });
  const panel = page.locator(".rt-speakers");
  await panel.getByRole("button", { name: "Separate speakers" }).click();
  await expect(panel.getByRole("alert")).toHaveText(
    "Separating speakers needs the record's audio. Make the record again.",
  );
  await shot(page, "speakers-no-audio-1280-en");
});
