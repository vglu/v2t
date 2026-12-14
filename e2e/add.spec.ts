/** Card 96: how many actions it takes from an empty window to a started record. */
import { expect, type Page, test } from "@playwright/test";
import { baseSettings, screens } from "../ui-shots/screens";
import { installTauriMock } from "../ui-shots/tauriMock";

async function start(page: Page, replies: Record<string, unknown> = {}) {
  const state = screens.home.state(baseSettings({ uiLanguage: "en", geminiApiKey: "made-up" }));
  state.replies["plugin:dialog|open"] = ["D:\\Мои видео\\-созвон 1.mp4"];
  state.replies.expand_media_paths = {
    files: ["D:\\a\\one.mp4"],
    emptyFolders: [],
    skippedNonMedia: [],
    skippedInFolders: 0,
    errors: [],
  };
  state.replies.run_brief_for_item = "C:\\Out\\call.brief.pdf";
  Object.assign(state.replies, replies);
  await installTauriMock(page, state);
  await page.goto("/");
  await expect(page.getByTestId("open-preferences-header")).toBeVisible();
}

/** Counts what the person does: one click, paste, choice in a dialog or drop each. */
function counter() {
  let count = 0;
  return {
    async act(action: () => Promise<unknown>, actions = 1) {
      count += actions;
      await action();
    },
    get count() {
      return count;
    },
  };
}

const invoked = (page: Page, cmd: string) =>
  page.evaluate((name) => (window as unknown as { __invoked: string[] }).__invoked.includes(name), cmd);

test("a file through the window: 3 actions", async ({ page }) => {
  await start(page);
  const user = counter();
  // The button, then the choice in the system dialog.
  await user.act(() => page.getByRole("button", { name: "Choose files…" }).click(), 2);
  await user.act(() => page.getByTestId("start-queue").click());

  await expect.poll(() => invoked(page, "acquire_media_item")).toBe(true);
  expect(user.count).toBe(3);
});

test("a link: 2 actions", async ({ page }) => {
  await start(page);
  const user = counter();
  await user.act(() => page.getByTestId("url-input").fill("https://youtu.be/demo"));
  await user.act(() => page.getByTestId("start-queue").click());

  await expect.poll(() => invoked(page, "acquire_media_item")).toBe(true);
  expect(user.count).toBe(2);
});

test("dragging in: 2 actions", async ({ page }) => {
  await start(page);
  const user = counter();
  // The window subscribes after it is drawn; a drop before that goes nowhere.
  await page.waitForFunction(() =>
    (window as unknown as { __listening: (e: string) => boolean }).__listening("tauri://drag-drop"),
  );
  await user.act(() =>
    page.evaluate(() => {
      const emit = (window as unknown as { __emit: (e: string, p: unknown) => void }).__emit;
      emit("tauri://drag-drop", { paths: ["D:\\a\\one.mp4"], position: { x: 1, y: 1 } });
    }),
  );
  await expect(page.getByTestId("queue-row")).toHaveCount(1);
  await user.act(() => page.getByTestId("start-queue").click());

  await expect.poll(() => invoked(page, "acquire_media_item")).toBe(true);
  expect(user.count).toBe(2);
});

/** Whether the whole element is in sight: nothing lies over it, nothing cuts it. */
const inSight = (page: Page, selector: string) =>
  page.locator(selector).evaluate((el) => {
    const box = el.getBoundingClientRect();
    return [box.top + 3, box.bottom - 3].every((y) =>
      el.contains(document.elementFromPoint(box.left + box.width / 2, y)),
    );
  });

for (const lang of ["en", "ru", "uk"] as const) {
  for (const [screen, selectors] of [
    ["add-summary", [".drop-zone", ".send-line", '[data-testid="start-queue"]']],
    ["add-missing", ['[data-testid="not-ready"]', ".drop-zone"]],
    // What was just added shows above the pinned row, at least its first file.
    ["add-files", [".added li >> nth=0", ".send-line", '[data-testid="start-queue"]']],
  ] as const) {
    test(`800×600 ${lang} ${screen}: the form is not cut`, async ({ page }) => {
      await page.setViewportSize({ width: 800, height: 600 });
      const shot = screens[screen];
      await installTauriMock(
        page,
        shot.state(baseSettings({ uiLanguage: lang, geminiApiKey: "made-up" })),
      );
      await page.goto("/");
      await expect(page.getByTestId("open-preferences-header")).toBeVisible();
      await shot.open?.(page);

      for (const selector of selectors) {
        expect(await inSight(page, selector), selector).toBe(true);
      }
    });
  }
}

test("a summary of a transcript: at most 4 actions", async ({ page }) => {
  // One file is chosen, not a list of them.
  await start(page, { "plugin:dialog|open": "D:\\Мои тексты\\-call.srt" });
  const user = counter();
  await user.act(() => page.getByRole("radio", { name: "Summary" }).check());
  await user.act(() => page.getByRole("button", { name: /From ready text/ }).click(), 2);

  await expect(page.getByTestId("file-summary")).toContainText("call.brief.pdf");
  expect(user.count).toBeLessThanOrEqual(4);
});
