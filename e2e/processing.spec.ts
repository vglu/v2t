import { expect, test, type Page } from "@playwright/test";
import { readFileSync } from "node:fs";
import { baseSettings, screens } from "../ui-shots/screens";
import { installTauriMock, type MockState } from "../ui-shots/tauriMock";

const items = [
  {
    id: "list",
    kind: "url",
    source: "https://youtube.com/playlist?list=demo",
    displayLabel: "Reels of the week",
    language: null,
    acquire: { status: "pending", attempts: 0 },
    transcribe: { status: "pending", attempts: 0 },
    subtasks: Array.from({ length: 12 }, (_, i) => ({
      id: `v${i + 1}`,
      index: i + 1,
      title: `A reel with a very long title about how the whole week was filmed, part ${i + 1}`,
      originalUrl: `https://youtu.be/v${i + 1}`,
      status: "pending",
    })),
  },
];

async function load(page: Page, language: string, state: MockState) {
  await page.setViewportSize({ width: 800, height: 600 });
  await installTauriMock(page, state);
  await page.goto("/");
  // The saved language is applied after the settings are read.
  const words = JSON.parse(readFileSync(`src/locales/${language}/common.json`, "utf8"));
  await expect(page.getByTestId("open-preferences-header")).toHaveText(words.preferences.open);
}

/** How many pixels of the element, brought into view, lie under the bottom bar. */
function covered(page: Page, testId: string, block: ScrollLogicalPosition | null) {
  return page.getByTestId(testId).evaluate((element, where) => {
    if (where) element.scrollIntoView({ block: where });
    const bar = document.querySelector<HTMLElement>(".batch-bar:not([hidden])");
    if (!bar) return 0;
    const a = element.getBoundingClientRect();
    const b = bar.getBoundingClientRect();
    return Math.max(0, Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top));
  }, block);
}

for (const language of ["en", "ru", "uk"] as const) {
  /** Card 97: the pinned bar never lies over a video brought into view. */
  test(`800×600 ${language}: the bottom bar does not cover the videos of a playlist`, async ({
    page,
  }) => {
    const state = screens["proc-refused"].state(baseSettings({ uiLanguage: language }));
    state.replies.load_ui_queue_state = { items, disk: {} };
    await load(page, language, state);
    await page.locator('[data-record="list"]').click();
    await expect(page.getByTestId("subtask-row-12")).toBeAttached();
    // Without a pinned bar there would be nothing to check.
    await expect(page.locator(".batch-bar--pinned")).toBeVisible();

    for (let n = 1; n <= 12; n++) {
      expect(
        await covered(page, `subtask-row-${n}`, "nearest"),
        `video ${n} lies under the bar`,
      ).toBeLessThanOrEqual(1);
    }
  });

  /** Card 97: on a refusal the yellow block is whole and "Retry" is at hand. */
  test(`800×600 ${language}: nothing covers the block of a refusal`, async ({ page }) => {
    const screen = screens["proc-refused"];
    await load(page, language, screen.state(baseSettings({ uiLanguage: language })));
    await screen.open?.(page);
    await expect(page.getByTestId("signin-result")).toBeVisible();

    const words = JSON.parse(readFileSync(`src/locales/${language}/queue.json`, "utf8"));
    await expect(
      page.locator(".record-refused").getByRole("button", { name: words.subtask.retry_aria }),
    ).toBeInViewport({ ratio: 1 });
    expect(await covered(page, "signin-result", null), "at first look").toBeLessThanOrEqual(1);
    expect(await covered(page, "signin-result", "end"), "scrolled to").toBeLessThanOrEqual(1);
  });
}
