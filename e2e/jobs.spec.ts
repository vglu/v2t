/** Card 139: the job screen with 123 files in a real browser. */
import AxeBuilder from "@axe-core/playwright";
import { expect, type Page, test } from "@playwright/test";
import { baseSettings, screens } from "../ui-shots/screens";
import { installTauriMock } from "../ui-shots/tauriMock";

const items = Array.from({ length: 123 }, (_, i) => ({
  id: `r${i}`,
  groupId: "g1",
  groupTitle: "Lectures",
  kind: "file",
  source: `D:\\media\\lecture ${i}.mp4`,
  displayLabel: `Lecture ${i} with a title long enough to be cut off in a narrow window`,
  language: null,
  scenario: "text",
  acquire: { status: "pending", attempts: 0 },
  transcribe: { status: "pending", attempts: 0 },
}));

async function openJob(page: Page) {
  await page.setViewportSize({ width: 800, height: 600 });
  const state = screens.home.state(baseSettings({ uiLanguage: "en" }));
  Object.assign(state.replies, {
    load_ui_queue_state: { items, disk: {} },
    ui_queue_unread_rows: 0,
  });
  await installTauriMock(page, state);
  await page.goto("/");
  await page.getByTestId("queue-row").getByRole("button").click();
  await expect(page.getByTestId("job-screen")).toBeVisible();
}

/** Whether nothing lies over the element and nothing cuts it. */
const inSight = (page: Page, selector: string) =>
  page.locator(selector).evaluate((el) => {
    const box = el.getBoundingClientRect();
    return [box.top + 3, box.bottom - 3].every((y) =>
      el.contains(document.elementFromPoint(box.left + box.width / 2, y)),
    );
  });

const sideways = (page: Page) =>
  page.evaluate(() =>
    [document.documentElement, document.querySelector(".shell-main")!].some(
      (el) => el.scrollWidth > el.clientWidth,
    ),
  );

test("800×600: 123 files scroll without stalling and nothing overlaps", async ({ page }) => {
  await openJob(page);
  await expect(page.locator(".job-table tbody tr")).toHaveCount(123);
  expect(await sideways(page)).toBe(false);
  await page.getByTestId("job-start").scrollIntoViewIfNeeded();
  expect(await inSight(page, '[data-testid="job-start"]')).toBe(true);

  const worst = await page.evaluate(async () => {
    const main = document.querySelector(".shell-main")!;
    let slowest = 0;
    let last = performance.now();
    for (let i = 1; i <= 30; i++) {
      main.scrollTop = (main.scrollHeight * i) / 30;
      await new Promise((done) => requestAnimationFrame(done));
      const now = performance.now();
      slowest = Math.max(slowest, now - last);
      last = now;
    }
    return slowest;
  });
  console.log(`123 files: worst scroll frame ${worst.toFixed(1)} ms`);
  expect(worst).toBeLessThan(250);
  // The head of the table stays in sight, with its filters.
  expect(await inSight(page, ".job-table th:nth-child(2) .column-filter > button")).toBe(true);

  for (const column of ["Name", "State"]) {
    await page.getByRole("button", { name: `${column}: filter` }).click();
    const box = (await page.locator(".column-filter-box").boundingBox())!;
    expect(box.x).toBeGreaterThanOrEqual(0);
    expect(box.x + box.width).toBeLessThanOrEqual(800);
    expect(await inSight(page, ".column-filter-box button[type=submit]")).toBe(true);
    await page.keyboard.press("Escape");
  }
});

test("800×600: the keyboard reaches the choices, the ticks, the filters and a record", async ({
  page,
}) => {
  await openJob(page);
  /** Press Tab until the focus is on `target`. */
  const tabTo = async (target: ReturnType<Page["locator"]>) => {
    for (let i = 0; i < 40; i++) {
      if (await target.evaluate((el) => el === document.activeElement)) return;
      await page.keyboard.press("Tab");
    }
    await expect(target).toBeFocused();
  };

  await tabTo(page.getByRole("radio", { name: "Text only" }));
  await tabTo(page.getByRole("combobox", { name: "Speech language" }));
  await tabTo(page.getByTestId("job-start"));
  await tabTo(page.getByRole("button", { name: "Remove from list" }));
  await tabTo(page.getByRole("checkbox", { name: "Take all shown files" }));
  await tabTo(page.getByRole("button", { name: "Name: filter" }));
  await page.keyboard.press("Enter");
  await page.keyboard.type("Lecture 12 with");
  await page.keyboard.press("Enter");
  await expect(page.locator(".job-table tbody tr")).toHaveCount(1);
  await tabTo(page.getByRole("checkbox", { name: /^Take Lecture 12 / }));
  await page.keyboard.press("Space");
  await expect(page.getByTestId("job-start")).toHaveText("Get texts: 122 records");
  await tabTo(page.getByRole("button", { name: /^Lecture 12 / }));
  await page.keyboard.press("Enter");

  const back = page.getByRole("button", { name: "Back to Lectures" });
  await expect(back).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("button", { name: /^Lecture 12 / })).toBeFocused();
});

test("the job screen and an open column filter pass axe", async ({ page }) => {
  await openJob(page);
  await page.getByRole("button", { name: "State: filter" }).click();
  const found = await new AxeBuilder({ page }).include(".job-screen").analyze();
  expect(found.violations.map((v) => `${v.id}: ${v.nodes[0]?.target}`)).toEqual([]);
});
