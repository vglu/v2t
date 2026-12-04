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
  await expect(page.getByTestId("app-version")).toBeVisible();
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

test("a summary of a transcript: at most 4 actions", async ({ page }) => {
  // One file is chosen, not a list of them.
  await start(page, { "plugin:dialog|open": "D:\\Мои тексты\\-call.srt" });
  const user = counter();
  await user.act(() => page.getByRole("radio", { name: "Summary" }).check());
  await user.act(() => page.getByRole("button", { name: /From a transcript/ }).click(), 2);

  await expect(page.getByTestId("file-summary")).toContainText("call.brief.pdf");
  expect(user.count).toBeLessThanOrEqual(4);
});
