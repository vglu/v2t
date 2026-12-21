/**
 * Card 149: "Export" must be found beside "Copy text", also in an 800×600
 * window with a video. Only a real layout can show that.
 * `SHOTS_DIR=<folder>` also saves pictures of the screen.
 */
import { expect, test, type Page } from "@playwright/test";
import { readFileSync } from "node:fs";
import { baseSettings, screens } from "../ui-shots/screens";
import { installTauriMock } from "../ui-shots/tauriMock";

const VIDEO = "/e2e-export.webm";

function record(hasTimes: boolean) {
  const count = 40;
  return {
    id: "rec-1",
    title: "Spring market planning",
    madeBy: hasTimes ? "local" : "imported",
    hasTimes,
    durationMs: 30_000,
    revision: 3,
    speakers: [],
    phrases: Array.from({ length: count }, (_, i) => ({
      id: i + 1,
      kind: "speech",
      startMs: hasTimes ? i * 500 : null,
      endMs: hasTimes ? i * 500 + 400 : null,
      text: `Phrase ${i + 1}. We talk about the spring market and who brings the tables.`,
      speakerId: null,
    })),
    paragraphs: Array.from({ length: count / 2 }, (_, i) => ({
      phraseIds: [2 * i + 1, 2 * i + 2],
      speakerId: null,
      startMs: hasTimes ? i * 1_000 : null,
      endMs: hasTimes ? i * 1_000 + 900 : null,
    })),
  };
}

const item = {
  id: "done",
  kind: "file",
  source: "D:\\Video\\market.webm",
  displayLabel: "Spring market planning",
  language: "en",
  acquire: { status: "done", attempts: 1 },
  transcribe: { status: "done", attempts: 1 },
  transcriptPath: "C:\\Out\\market.txt",
};

type Options = {
  width: number;
  height: number;
  language?: string;
  theme?: string;
  video?: boolean;
  hasTimes?: boolean;
};

async function open(page: Page, options: Options) {
  const { width, height, language = "en", theme = "light" } = options;
  const { video = false, hasTimes = true } = options;
  await page.setViewportSize({ width, height });
  if (video) {
    const clip = readFileSync("e2e/fixtures/player.webm");
    await page.route(`**${VIDEO}`, (route) =>
      route.fulfill({ status: 200, contentType: "video/webm", body: clip }),
    );
  }
  const doc = record(hasTimes);
  const state = screens["record-done"].state({
    ...baseSettings,
    uiLanguage: language,
    uiTheme: theme as never,
  });
  await installTauriMock(page, {
    replies: {
      ...state.replies,
      load_ui_queue_state: { items: [item], disk: {} },
      read_record_text: "text",
      open_record_for_item: doc.id,
      read_record: doc,
      record_clipboard_text: "text",
      export_record: "C:\\Out\\Spring market planning (2).txt",
      ...(video
        ? { open_record_media: { path: VIDEO, kind: "video", from: "original" } }
        : {}),
    },
  });
  await page.addInitScript(
    ({ language, theme }) => {
      Object.defineProperty(navigator, "language", { get: () => language });
      Object.defineProperty(navigator, "languages", { get: () => [language] });
      localStorage.setItem("v2t.appearance", JSON.stringify({ theme, skin: "studio" }));
    },
    { language, theme },
  );
  await page.goto("/");
  const opener = page.getByTestId("open-records");
  await page.getByTestId("queue-row").first().waitFor({ state: "attached" });
  if (await opener.isVisible()) await opener.click();
  await page.locator(`[data-record="${item.id}"]`).click();
  await expect(page.locator("[data-block]").first()).toBeVisible();
  if (video) await expect(page.getByTestId("record-media")).toBeVisible();
}

async function shot(page: Page, name: string) {
  const folder = process.env.SHOTS_DIR;
  if (folder) await page.screenshot({ path: `${folder}/${name}.png` });
}

const sizes = [
  { width: 800, height: 600, language: "en", theme: "light", video: true, hasTimes: true },
  { width: 800, height: 600, language: "ru", theme: "dark", video: false, hasTimes: false },
  { width: 800, height: 600, language: "de", theme: "light", video: true, hasTimes: false },
  { width: 1280, height: 800, language: "en", theme: "light", video: false, hasTimes: true },
  { width: 360, height: 700, language: "de", theme: "light", video: false, hasTimes: true },
];

for (const options of sizes) {
  const { width, height, language, video, hasTimes } = options;
  const name = `${width}-${language}${video ? "-video" : ""}${hasTimes ? "" : "-no-times"}`;

  test(`${name}: Save as is beside Copy text and its list fits the window`, async ({ page }) => {
    await open(page, options);
    const bar = page.getByTestId("result-bar");
    const button = bar.locator(".result-export > button");
    await expect(button).toBeInViewport({ ratio: 1 });
    const copy = (await bar.locator(".result-copy").boundingBox())!;
    const own = (await button.boundingBox())!;
    if (width >= 800) expect(Math.abs(own.y + own.height / 2 - copy.y - copy.height / 2)).toBeLessThan(24);
    await shot(page, `${name}-closed`);

    await button.click();
    const list = page.locator("#result-export-list");
    await shot(page, `${name}-open`);
    await expect(list).toBeInViewport({ ratio: 1 });
    // Each choice is really on top: nothing of the page covers it.
    for (const choice of await list.getByRole("button").all()) {
      const box = (await choice.boundingBox())!;
      const onTop = await choice.evaluate(
        (el, [x, y]) => el.contains(document.elementFromPoint(x, y)),
        [box.x + box.width / 2, box.y + box.height / 2],
      );
      expect(onTop).toBe(true);
    }
    await expect(list.getByRole("button", { name: /\(\.srt\)/ })).toBeEnabled({ enabled: hasTimes });

    await list.getByRole("button", { name: /\(\.txt\)/ }).click();
    await expect(page.getByTestId("export-status")).toContainText("(2).txt");
    await shot(page, `${name}-saved`);
    const wide = await page.evaluate(
      () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
    );
    expect(wide).toBeLessThanOrEqual(0);
  });
}
