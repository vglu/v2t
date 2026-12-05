/** Card 101: the example of a result is in sight at 800×600 without scrolling. */
import { expect, test } from "@playwright/test";
import { baseSettings, screens } from "../ui-shots/screens";
import { installTauriMock } from "../ui-shots/tauriMock";

for (const lang of ["en", "ru", "uk"] as const) {
  test(`800×600 ${lang}: the example of a result is in sight on the first run`, async ({ page }) => {
    await page.setViewportSize({ width: 800, height: 600 });
    const shot = screens["first-run"];
    await installTauriMock(page, shot.state(baseSettings({ uiLanguage: lang })));
    await page.goto("/");
    await expect(page.getByTestId("open-preferences-header")).toBeVisible();
    await shot.open?.(page);

    // The example, and the way to choose a file: the first run has no other.
    for (const selector of [".examples article", ".choose-files button"]) {
      const seen = await page.locator(selector).first().evaluate((el) => {
        const box = el.getBoundingClientRect();
        // Nothing lies over it and nothing cuts it.
        return [box.top + 3, box.bottom - 3].every((y) =>
          el.contains(document.elementFromPoint(box.left + box.width / 2, y)),
        );
      });
      expect(seen, selector).toBe(true);
    }
  });
}
