/**
 * Card 154: typing into a paragraph, in a real browser. Only there does a
 * field have its own Ctrl+Z, a layout and a place the view can jump from.
 * `SHOTS_DIR=<folder>` also saves pictures of the screen.
 */
import { expect, test, type Page } from "@playwright/test";
import { baseSettings, screens } from "../ui-shots/screens";
import { installTauriMock } from "../ui-shots/tauriMock";

const COUNT = 60;

const doc = {
  id: "rec-1",
  title: "Spring market planning",
  madeBy: "local",
  hasTimes: true,
  durationMs: 600_000,
  revision: 0,
  canUndo: false,
  canRedo: false,
  speakers: [{ id: 1, ordinal: 1, name: "Maya" }],
  phrases: Array.from({ length: COUNT }, (_, i) => ({
    id: i + 1,
    kind: "speech",
    startMs: i * 5_000,
    endMs: i * 5_000 + 4_000,
    text: `Phrase ${i + 1}. We talk about the spring markat and who brings the tables.`,
    speakerId: 1,
  })),
  paragraphs: Array.from({ length: COUNT / 2 }, (_, i) => ({
    phraseIds: [2 * i + 1, 2 * i + 2],
    speakerId: 1,
    startMs: 2 * i * 5_000,
    endMs: (2 * i + 1) * 5_000 + 4_000,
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
  skin?: string;
  language?: string;
  /** The text of the first phrase, when the usual one will not do. */
  first?: string;
};

async function open(page: Page, options: Options) {
  const { width, height, theme = "light", skin = "studio", language = "en" } = options;
  await page.setViewportSize({ width, height });
  const state = screens["record-done"].state({
    ...baseSettings,
    uiLanguage: language,
    uiTheme: theme as never,
    uiSkin: skin as never,
  });
  await installTauriMock(page, {
    replies: {
      ...state.replies,
      load_ui_queue_state: { items: [item], disk: {} },
      read_record_text: "text",
      open_record_for_item: doc.id,
      record_clipboard_text: "text",
    },
  });
  // The store, as far as the window sees it.
  await page.addInitScript(
    ({ start, language, theme, skin }) => {
      Object.defineProperty(navigator, "language", { get: () => language });
      Object.defineProperty(navigator, "languages", { get: () => [language] });
      localStorage.setItem("v2t.appearance", JSON.stringify({ theme, skin }));
      const w = window as unknown as {
        __TAURI_INTERNALS__: { invoke: (cmd: string, args?: any) => Promise<unknown> };
        __applied: unknown[];
      };
      const real = w.__TAURI_INTERNALS__.invoke;
      let now = start;
      const past: (typeof start.phrases)[] = [];
      let future: (typeof start.phrases)[] = [];
      w.__applied = [];
      const change = (phrases: typeof start.phrases) => {
        now = {
          ...now,
          phrases,
          revision: now.revision + 1,
          canUndo: past.length > 0,
          canRedo: future.length > 0,
        };
        return now.revision;
      };
      w.__TAURI_INTERNALS__.invoke = async (cmd, args) => {
        if (cmd === "read_record") return structuredClone(now);
        if (cmd === "apply_record_op") {
          w.__applied.push(args.op.texts);
          past.push(now.phrases);
          future = [];
          return change(
            now.phrases.map((p) => {
              const by = args.op.texts.find((t: { phraseId: number }) => t.phraseId === p.id);
              return by ? { ...p, text: by.text } : p;
            }),
          );
        }
        if (cmd === "undo_record" && past.length) {
          const before = past.pop()!;
          future.push(now.phrases);
          return change(before);
        }
        if (cmd === "redo_record" && future.length) {
          const next = future.pop()!;
          past.push(now.phrases);
          return change(next);
        }
        return real(cmd, args);
      };
    },
    {
      start: options.first
        ? { ...doc, phrases: [{ ...doc.phrases[0], text: options.first }, ...doc.phrases.slice(1)] }
        : doc,
      language,
      theme,
      skin,
    },
  );
  await page.goto("/");
  const opener = page.getByTestId("open-records");
  await page.getByTestId("queue-row").first().waitFor({ state: "attached" });
  if (await opener.isVisible()) await opener.click();
  await page.locator(`[data-record="${item.id}"]`).click();
  await expect(page.locator("[data-block]").first()).toBeVisible();
}

const applied = (page: Page) =>
  page.evaluate(() => (window as unknown as { __applied: unknown[] }).__applied.length);

async function shot(page: Page, name: string) {
  const folder = process.env.SHOTS_DIR;
  if (folder) await page.screenshot({ path: `${folder}/${name}.png` });
}

test("a paste is joined into the line it lands in, the text's own breaks stay", async ({ page }) => {
  await open(page, { width: 1280, height: 800, first: "apples\nbananas" });
  await page.locator('[data-block="1"]').focus();
  await page.keyboard.press("F2");
  const field = page.getByRole("textbox", { name: "Text of the paragraph" });
  await expect(field).toBeFocused();
  const start = await field.inputValue();
  await field.evaluate((own: HTMLTextAreaElement) => own.setSelectionRange(6, 6));

  // What a paste delivers, without the clipboard of the machine.
  await page.keyboard.insertText("\nand\n\npears");
  await page.keyboard.type(" too");
  await page.keyboard.press("Enter");

  await expect(field).toHaveValue(`apples and pears too${start.slice(6)}`);
  expect(start.slice(6, 14)).toBe("\nbananas");
});

test("Ctrl+Z is the field's until the text is saved, then the store's", async ({ page }) => {
  await open(page, { width: 1280, height: 800 });
  const paragraph = page.locator('[data-block="1"]');
  await paragraph.focus();
  await page.keyboard.press("F2");
  const field = page.getByRole("textbox", { name: "Text of the paragraph" });
  await expect(field).toBeFocused();
  const start = await field.inputValue();

  await page.keyboard.type(" Typed");
  await page.keyboard.press("Control+z");
  // The field's own undo: nothing was sent to the store.
  await expect(field).not.toHaveValue(`${start} Typed`);
  expect((await field.inputValue()).length).toBeLessThan(start.length + 6);
  expect(await applied(page)).toBe(0);

  await field.fill(start.replace("markat", "market"));
  await expect(page.locator(".rt-saved")).toBeVisible();
  expect(await applied(page)).toBe(1);
  await field.focus();
  await page.keyboard.press("Control+z");
  await expect(field).toHaveValue(start);
  await page.keyboard.press("Control+y");
  await expect(field).toHaveValue(start.replace("markat", "market"));

  await page.keyboard.press("Control+Enter");
  await expect(field).toHaveCount(0);
  await expect(paragraph).toBeFocused();
  await page.keyboard.press("Control+z");
  await expect(paragraph).toContainText("markat and");
});

for (const [width, height] of [
  [1280, 800],
  [800, 600],
]) {
  test(`${width}×${height}: typing keeps the view where it is`, async ({ page }) => {
    await open(page, { width, height });
    await page.mouse.move(width - 150, height / 2);
    for (let i = 0; i < 3; i++) await page.mouse.wheel(0, 500);
    await page.waitForTimeout(500);
    // The first paragraph seen whole under the bar.
    const block = await page.evaluate(() => {
      const bar = document.querySelector(".result-bar")!.getBoundingClientRect().bottom;
      for (const p of document.querySelectorAll<HTMLElement>("[data-block]")) {
        if (p.getBoundingClientRect().top >= bar) return p.dataset.block!;
      }
      return "";
    });
    const paragraph = page.locator(`[data-block="${block}"]`);
    await paragraph.hover();
    await paragraph.getByRole("button", { name: /^Edit the paragraph/ }).click();
    const field = page.getByRole("textbox", { name: "Text of the paragraph" });
    await expect(field).toBeInViewport();
    const top = (await field.boundingBox())!.y;
    await page.keyboard.type(" and the chairs");
    await expect(page.locator(".rt-saved")).toBeVisible();
    await page.waitForTimeout(300);
    expect(Math.abs((await field.boundingBox())!.y - top)).toBeLessThan(40);
    // Nothing runs off the side.
    expect(
      await page.evaluate(() => document.documentElement.scrollWidth - innerWidth),
    ).toBeLessThanOrEqual(0);
  });
}

for (const [width, height, theme, skin, language] of [
  [1280, 800, "light", "studio", "en"],
  [1280, 800, "dark", "studio", "ru"],
  [800, 600, "light", "studio", "ru"],
  [800, 600, "dark", "paper", "de"],
  [800, 600, "light", "paper", "en"],
] as const) {
  test(`pictures ${width}×${height} ${theme} ${skin} ${language}`, async ({ page }) => {
    test.skip(!process.env.SHOTS_DIR, "pictures were not asked for");
    await open(page, { width, height, theme, skin, language });
    const paragraph = page.locator('[data-block="1"]');
    await paragraph.focus();
    await shot(page, `${width}-${theme}-${skin}-${language}-focus`);
    await page.keyboard.press("F2");
    await page.keyboard.type(" Typed.");
    await expect(page.locator(".rt-saved")).toBeVisible();
    await shot(page, `${width}-${theme}-${skin}-${language}-editing`);
    await page.keyboard.press("Control+Enter");
    await shot(page, `${width}-${theme}-${skin}-${language}-saved`);
  });
}
