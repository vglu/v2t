/**
 * Card 151: hiding the column beside a record reflows its text, and the place
 * being read must stay where it is. Only a real layout can show that.
 */
import { expect, test, type Page } from "@playwright/test";
import { readFileSync } from "node:fs";
import { baseSettings, screens } from "../ui-shots/screens";
import { installTauriMock } from "../ui-shots/tauriMock";

const COUNT = 240;
/** Phrases 100 ms apart, so that all of them are inside the 30 s of the file. */
const STEP = 100;
const VIDEO = "/e2e-player.webm";

const text = (i: number) =>
  `Phrase ${i + 1}. We talk about the spring market, the stall list, who brings the tables and when the doors open for the first visitors.`;

const doc = {
  id: "rec-1",
  title: "Spring market planning",
  madeBy: "local",
  hasTimes: true,
  durationMs: 30_000,
  speakers: [
    { id: 1, ordinal: 1, name: "Maya" },
    { id: 2, ordinal: 2, name: "Oleh" },
  ],
  phrases: Array.from({ length: COUNT }, (_, i) => ({
    id: i + 1,
    kind: "speech",
    startMs: i * STEP,
    endMs: (i + 1) * STEP,
    text: text(i),
    speakerId: (i % 2) + 1,
  })),
  paragraphs: Array.from({ length: COUNT / 2 }, (_, i) => ({
    phraseIds: [2 * i + 1, 2 * i + 2],
    speakerId: (i % 2) + 1,
    startMs: 2 * i * STEP,
    endMs: (2 * i + 2) * STEP,
  })),
};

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

async function open(page: Page, width: number, height: number) {
  await page.setViewportSize({ width, height });
  const clip = readFileSync("e2e/fixtures/player.webm");
  // A media element asks for ranges: without them it cannot seek.
  await page.route(`**${VIDEO}`, (route) => {
    const range = /bytes=(\d+)-(\d*)/.exec(route.request().headers().range ?? "");
    const from = range ? Number(range[1]) : 0;
    const to = range?.[2] ? Number(range[2]) : clip.length - 1;
    return route.fulfill({
      status: range ? 206 : 200,
      contentType: "video/webm",
      headers: {
        "Accept-Ranges": "bytes",
        "Content-Range": `bytes ${from}-${to}/${clip.length}`,
      },
      body: clip.subarray(from, to + 1),
    });
  });
  const state = screens["record-done"].state({ ...baseSettings, uiLanguage: "en" });
  await installTauriMock(page, {
    replies: {
      ...state.replies,
      load_ui_queue_state: { items: [item], disk: {} },
      read_record_text: "text",
      open_record_for_item: doc.id,
      read_record: doc,
      record_clipboard_text: "text",
      open_record_media: { path: VIDEO, kind: "video", from: "original" },
    },
  });
  await page.goto("/");
  const opener = page.getByTestId("open-records");
  await page.getByTestId("queue-row").first().waitFor({ state: "attached" });
  if (await opener.isVisible()) await opener.click();
  await page.locator(`[data-record="${item.id}"]`).click();
  await expect(page.getByTestId("record-media")).toBeVisible();
  await expect
    .poll(() => page.getByTestId("record-media").evaluate((m: HTMLVideoElement) => m.videoWidth))
    .toBeGreaterThan(0);
}

/** The first phrase whose first line is seen under the bars. */
const reading = (page: Page) =>
  page.evaluate(() => {
    for (const span of document.querySelectorAll<HTMLElement>("[data-phrase]")) {
      const line = span.getClientRects()[0];
      if (!line || line.top < 0 || line.bottom > innerHeight) continue;
      const hit = document.elementFromPoint(line.left + 10, line.top + line.height / 2);
      if (hit === span) return { id: Number(span.dataset.phrase), top: line.top };
    }
    return null;
  });

/** Where the phrase is now, and whether it can be seen there. */
const place = (page: Page, id: number) =>
  page.evaluate((id) => {
    const span = document.querySelector<HTMLElement>(`[data-phrase="${id}"]`);
    const line = span?.getClientRects()[0];
    if (!span || !line) return { top: NaN, seen: false };
    const hit = document.elementFromPoint(line.left + 10, line.top + line.height / 2);
    return { top: line.top, seen: hit === span };
  }, id);

async function scrollDown(page: Page, width: number, height: number) {
  await page.mouse.move(width - 150, height / 2);
  for (let i = 0; i < 8; i++) await page.mouse.wheel(0, 900);
  await page.waitForTimeout(600);
}

/** Presses the button and says that the phrase stayed seen, near where it was. */
/** The side panel is an item of the "⋯" list (card 210): it is opened first. */
async function press(page: Page, button: string) {
  if (/side panel/.test(button)) await page.getByRole("button", { name: "More actions" }).click();
  await page.getByRole("button", { name: button }).click();
}

async function stays(page: Page, button: string, id: number, top: number) {
  await press(page, button);
  await page.waitForTimeout(400);
  const now = await place(page, id);
  expect(now.seen, `phrase ${id} is seen after "${button}"`).toBe(true);
  // Under a video that came back it moves down to stay seen, and only then.
  expect(Math.abs(now.top - top), `phrase ${id} after "${button}"`).toBeLessThan(200);
  return now.top;
}

for (const [width, height] of [
  [1280, 800],
  [800, 600],
]) {
  test(`${width}×${height}: the place read stays when the column is hidden and shown`, async ({
    page,
  }) => {
    await open(page, width, height);
    await scrollDown(page, width, height);
    const before = await reading(page);
    expect(before).not.toBeNull();
    let top = before!.top;
    for (const button of ["Hide side panel", "Show side panel", "Hide side panel", "Show side panel"]) {
      top = await stays(page, button, before!.id, top);
    }
    // Twice there and back does not creep away.
    expect((await reading(page))!.id).toBeGreaterThanOrEqual(before!.id - 1);
    expect((await reading(page))!.id).toBeLessThanOrEqual(before!.id + 1);
  });

  test(`${width}×${height}: the place read stays when the video alone is hidden`, async ({
    page,
  }) => {
    await open(page, width, height);
    await scrollDown(page, width, height);
    const before = await reading(page);
    const top = await stays(page, "Hide video", before!.id, before!.top);
    await stays(page, "Show video", before!.id, top);
  });

  test(`${width}×${height}: the phrase played stays in view when the column is hidden`, async ({
    page,
  }) => {
    await open(page, width, height);
    await scrollDown(page, width, height);
    // The lowest phrase seen whole: a reflow alone would push it out.
    const { id, x, y } = await page.evaluate(() => {
      const player = document.querySelector(".result-player")!.getBoundingClientRect();
      // Empty, the bar at the foot takes no place.
      const foot = player.height ? player.top : innerHeight;
      let found = { id: 0, x: 0, y: 0 };
      for (const span of document.querySelectorAll<HTMLElement>("[data-phrase]")) {
        const line = span.getClientRects()[0];
        if (!line || line.bottom > foot) continue;
        const point = { x: line.left + 10, y: line.top + line.height / 2 };
        if (document.elementFromPoint(point.x, point.y) === span) {
          found = { id: Number(span.dataset.phrase), ...point };
        }
      }
      return found;
    });
    await page.mouse.click(x, y);
    await expect(page.locator(".rt-now")).toHaveAttribute("data-phrase", String(id));
    await page.keyboard.press("k");
    for (const button of ["Hide side panel", "Show side panel"]) {
      await press(page, button);
      await page.waitForTimeout(400);
      expect((await place(page, id)).seen, `the phrase played, after "${button}"`).toBe(true);
    }
  });
}
