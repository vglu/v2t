import { expect, test } from "@playwright/test";
import { installTauriMock } from "../ui-shots/tauriMock";

const items = [
  {
    id: "list",
    kind: "url",
    source: "https://youtube.com/playlist?list=demo",
    displayLabel: "Reels of the week",
    language: null,
    acquire: { status: "error", attempts: 1, detail: "HTTP Error 404" },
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

/** Card 97: the pinned bar never lies over a video brought into view. */
test("800×600: the bottom bar does not cover the videos of a playlist", async ({ page }) => {
  await page.setViewportSize({ width: 800, height: 600 });
  await installTauriMock(page, {
    replies: { load_ui_queue_state: { items, disk: {} }, ui_queue_unread_rows: 0 },
  });
  await page.goto("/");
  await page.locator('[data-record="list"]').click();
  await expect(page.getByTestId("subtask-row-12")).toBeAttached();

  for (let n = 1; n <= 12; n++) {
    const covered = await page.getByTestId(`subtask-row-${n}`).evaluate((row) => {
      row.scrollIntoView({ block: "nearest" });
      const bar = document.querySelector<HTMLElement>(".batch-bar:not([hidden])");
      if (!bar) return 0;
      const a = row.getBoundingClientRect();
      const b = bar.getBoundingClientRect();
      return Math.max(0, Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top));
    });
    expect(covered, `video ${n} lies under the bar`).toBeLessThanOrEqual(1);
  }
});
