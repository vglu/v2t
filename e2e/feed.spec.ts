import { expect, test } from "@playwright/test";
import { installTauriMock } from "../ui-shots/tauriMock";

const items = Array.from({ length: 500 }, (_, i) => ({
  id: `r${i}`,
  kind: "url",
  source: `https://example.com/${i}`,
  displayLabel: `Recording number ${i} with a title long enough to wrap`,
  language: null,
  acquire: { status: "done", attempts: 1 },
  transcribe: { status: "done", attempts: 1 },
  transcriptPath: `C:\\Out\\${i}.txt`,
}));

/** Card 95: typing and scrolling stay smooth with 500 records. */
test("500 records: typing and scrolling do not stall", async ({ page }) => {
  await installTauriMock(page, {
    replies: { load_ui_queue_state: { items, disk: {} }, ui_queue_unread_rows: 0 },
  });
  await page.goto("/");
  await expect(page.getByTestId("queue-row")).toHaveCount(500);

  const input = page.getByTestId("url-input");
  const typingStart = Date.now();
  await input.pressSequentially("https://example.com/typed-while-the-feed-is-full");
  const perKey = (Date.now() - typingStart) / 48;

  const scroll = await page.evaluate(async () => {
    const list = document.querySelector(".feed-list")!;
    let worst = 0;
    let last = performance.now();
    for (let i = 1; i <= 30; i++) {
      list.scrollTop = (list.scrollHeight * i) / 30;
      await new Promise((done) => requestAnimationFrame(done));
      const now = performance.now();
      worst = Math.max(worst, now - last);
      last = now;
    }
    return worst;
  });

  console.log(`500 records: ${perKey.toFixed(1)} ms per key, worst scroll frame ${scroll.toFixed(1)} ms`);
  expect(perKey).toBeLessThan(100);
  expect(scroll).toBeLessThan(250);
});
