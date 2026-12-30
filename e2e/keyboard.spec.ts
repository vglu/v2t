/**
 * Card 107: the two scenarios and the windows with the keyboard only.
 * No mouse and no `click()`: only `page.keyboard`. What is brought to a state by the mock is data.
 */
import { expect, test, type Page } from "@playwright/test";
import { baseSettings, screens } from "../ui-shots/screens";
import { installTauriMock, type MockState } from "../ui-shots/tauriMock";

const TEXT = "Всем привет! Сегодня покажу, как я снимаю неделю роликов за один вечер.";

async function load(page: Page, state: MockState, size = { width: 800, height: 600 }) {
  await page.setViewportSize(size);
  await installTauriMock(page, state);
  // The clipboard of the test: what was copied is read back.
  await page.addInitScript(() => {
    const w = window as unknown as { __copied: string[] };
    w.__copied = [];
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText: async (words: string) => void w.__copied.push(words) },
    });
  });
  await page.goto("/");
  // Narrow windows keep "Settings" in the closed sheet and show the sheet's button instead.
  const ready = page.getByTestId("open-preferences-header").or(page.getByTestId("open-records"));
  await expect(ready.filter({ visible: true }).first()).toBeVisible();
}

/** Tab (no mouse) until the focus is on what `selector` names; the stops passed on the way are returned. */
async function tabTo(page: Page, selector: string, max = 40): Promise<string[]> {
  const passed: string[] = [];
  for (let i = 0; i < max; i++) {
    await page.keyboard.press("Tab");
    const stop = await page.evaluate((sel) => {
      const el = document.activeElement;
      if (!el || el === document.body) return { hit: false, name: "body", ring: false };
      const name = `${el.tagName.toLowerCase()}${el.getAttribute("data-testid") ? `[${el.getAttribute("data-testid")}]` : ""}`;
      return { hit: el.matches(sel), name, ring: el.matches(":focus-visible") };
    }, selector);
    expect(stop.ring || stop.name === "body", `no visible focus on ${stop.name}`).toBe(true);
    if (stop.hit) return passed;
    passed.push(stop.name);
  }
  throw new Error(`Tab never reached ${selector}; passed ${passed.join(", ")}`);
}

const focused = (page: Page) =>
  page.evaluate(() => {
    const el = document.activeElement;
    return el ? (el.getAttribute("data-testid") ?? el.className ?? el.tagName) : "";
  });

test("add a link → get the text → copy, with the keyboard only", async ({ page }) => {
  const state = screens.home.state(baseSettings({ uiLanguage: "en" }));
  state.replies.acquire_media_item = {
    kind: "completed",
    transcriptPath: "C:\\Users\\demo\\Documents\\v2t\\reels.txt",
    summary: "",
  };
  state.replies.pending_sends = [];
  state.replies.read_record_text = TEXT;
  await load(page, state);

  // The link comes before the main button in the order of Tab.
  const before = await tabTo(page, '[data-testid="url-input"]');
  expect(before).not.toContain("button[start-queue]");
  await page.keyboard.type("https://youtu.be/demo-keyboard");
  await tabTo(page, '[data-testid="start-queue"]');
  await page.keyboard.press("Enter");

  // The record is done in the feed; open it with the keyboard.
  await expect(page.getByTestId("queue-row").locator("button.feed-item")).toBeAttached();
  await expect(page.locator(".state--done").first()).toBeAttached();
  // No reset of the focus between steps: the order of Tab is what is checked.
  await tabTo(page, "button.feed-item");
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("result-text")).toBeVisible();
  await tabTo(page, ".result-copy");
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("copy-status")).toHaveText(/./);
  expect(await page.evaluate(() => (window as unknown as { __copied: string[] }).__copied)).toEqual([TEXT]);
});

test("a summary of a finished record → copy, with the keyboard only", async ({ page }) => {
  await load(page, screens["summary-ready"].state(baseSettings({ uiLanguage: "en" })));
  await tabTo(page, '[data-record="job"]');
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("summary-result")).toBeVisible();
  await tabTo(page, ".summary-result .result-copy");
  await page.keyboard.press("Space");
  const copied = await page.evaluate(() => (window as unknown as { __copied: string[] }).__copied);
  expect(copied).toEqual(["Release call"]);
  await expect(page.locator('[role="status"]', { hasText: /./ }).first()).toBeAttached();
});

test("the help window: Esc closes it and the focus goes back to its button", async ({ page }) => {
  await load(page, screens.home.state(baseSettings({ uiLanguage: "en" })));
  await tabTo(page, '[data-testid="open-help"]');
  await page.keyboard.press("Enter");
  await expect(page.getByRole("dialog")).toBeVisible();
  // Tab does not leave the window.
  for (let i = 0; i < 25; i++) {
    await page.keyboard.press("Tab");
    expect(await page.evaluate(() => document.activeElement?.closest('[role="dialog"]') !== null)).toBe(true);
  }
  await page.keyboard.press("Escape");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  expect(await focused(page)).toBe("open-help");
});

test("the consent window: Esc closes it and the focus goes back to Start", async ({ page }) => {
  await load(page, screens.consent.state(baseSettings({ uiLanguage: "en" })));
  await expect(page.getByTestId("queue-row").first()).toBeAttached();
  await tabTo(page, '[data-testid="start-queue"]');
  await page.keyboard.press("Enter");
  await expect(page.getByRole("dialog")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  expect(await focused(page)).toBe("start-queue");
});

test("the sheet of records (narrow window): Esc closes it, the focus goes back to its button", async ({ page }) => {
  await load(page, screens.records.state(baseSettings({ uiLanguage: "en" })), { width: 375, height: 800 });
  await tabTo(page, '[data-testid="open-records"]');
  await page.keyboard.press("Enter");
  await expect(page.getByRole("dialog", { name: /.+/ })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.locator(".feed--open")).toHaveCount(0);
  expect(await focused(page)).toBe("open-records");
});

test("the records beside the screen (wide window) are not a modal window", async ({ page }) => {
  await load(page, screens.records.state(baseSettings({ uiLanguage: "en" })), { width: 1024, height: 700 });
  await expect(page.locator("#record-feed")).not.toHaveAttribute("aria-modal", "true");
});

test("the settings screen: reached and left with the keyboard", async ({ page }) => {
  await load(page, screens.home.state(baseSettings({ uiLanguage: "en" })));
  await tabTo(page, '[data-testid="open-preferences-header"]');
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("settings-simple")).toBeVisible();
  await tabTo(page, '[data-testid="settings-back"]');
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("settings-simple")).toHaveCount(0);
  // The way out gives the focus back to the button that opened the screen.
  expect(await focused(page)).toBe("open-preferences-header");
});

test("a wide window: the sheet does not come back by itself, arrows open the next record", async ({ page }) => {
  await load(page, screens.records.state(baseSettings({ uiLanguage: "en" })), { width: 375, height: 800 });
  await tabTo(page, '[data-testid="open-records"]');
  await page.keyboard.press("Enter");
  await expect(page.locator(".feed--open")).toHaveCount(1);
  await page.setViewportSize({ width: 1024, height: 700 });
  await expect(page.locator(".feed--open")).toHaveCount(0);
  await expect(page.locator("#record-feed")).not.toHaveAttribute("aria-modal", "true");
  await tabTo(page, "button.feed-item");
  const first = await page.evaluate(() => document.activeElement?.getAttribute("data-record"));
  await page.keyboard.press("ArrowDown");
  const second = await page.evaluate(() => document.activeElement?.getAttribute("data-record"));
  expect(second).not.toBe(first);
  // The next record is open, not only focused.
  await expect(page.locator(`button.feed-item[data-record="${second}"]`)).toHaveAttribute("aria-current", "true");
  await page.setViewportSize({ width: 375, height: 800 });
  await expect(page.locator(".feed--open")).toHaveCount(0);
  await expect(page.locator('#record-feed[aria-modal="true"]')).toHaveCount(0);
});
