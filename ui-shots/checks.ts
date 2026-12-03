/**
 * Automatic checks of `.scratch/v2t-3.0/issues/ui-acceptance.md`, point 3, plus visible focus.
 *
 * Limits: the background under a text is the stack of `background-color` of its ancestors, so
 * gradients and images are not seen; disabled controls are left out, as in WCAG.
 */
import type { Page } from "@playwright/test";

const NARROW = 760;
const MIN_TEXT_PX = 12;
const MIN_TARGET_PX = 44;
const MAX_TAB_STOPS = 40;

export async function checkLayout(page: Page): Promise<string[]> {
  return page.evaluate(
    ({ NARROW, MIN_TEXT_PX, MIN_TARGET_PX }) => {
      const found = new Set<string>();
      const canvas = document.createElement("canvas");
      canvas.width = canvas.height = 1;
      const ctx = canvas.getContext("2d", { willReadFrequently: true })!;
      type Rgba = [number, number, number, number];
      /** Any CSS colour (also `color-mix` results) as sRGB with alpha. */
      const rgba = (color: string): Rgba => {
        ctx.clearRect(0, 0, 1, 1);
        ctx.fillStyle = color;
        ctx.fillRect(0, 0, 1, 1);
        const [r, g, b, a] = ctx.getImageData(0, 0, 1, 1).data;
        return [r, g, b, a / 255];
      };
      const over = (top: Rgba, under: Rgba): Rgba => {
        const a = top[3];
        const mix = (i: 0 | 1 | 2) => top[i] * a + under[i] * (1 - a);
        return [mix(0), mix(1), mix(2), 1];
      };
      const luminance = (c: Rgba) => {
        const f = (v: number) => ((v /= 255) <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
        return 0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2]);
      };
      const ratio = (a: Rgba, b: Rgba) => {
        const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
        return (hi + 0.05) / (lo + 0.05);
      };
      const backgroundOf = (el: Element): Rgba => {
        const layers: Rgba[] = [];
        for (let e: Element | null = el; e; e = e.parentElement) {
          const c = rgba(getComputedStyle(e).backgroundColor);
          if (c[3] > 0) layers.push(c);
          if (c[3] === 1) break;
        }
        return layers.reverse().reduce((under, top) => over(top, under), [255, 255, 255, 1] as Rgba);
      };
      const opacityOf = (el: Element) => {
        let opacity = 1;
        for (let e: Element | null = el; e; e = e.parentElement) {
          opacity *= Number(getComputedStyle(e).opacity);
        }
        return opacity;
      };
      const name = (el: Element) => {
        const cls = typeof el.className === "string" && el.className ? `.${el.className.split(" ")[0]}` : "";
        const text = (el.textContent || el.getAttribute("placeholder") || el.getAttribute("aria-label") || "")
          .trim()
          .replace(/\s+/g, " ")
          .slice(0, 32);
        return `${el.tagName.toLowerCase()}${cls} «${text}»`;
      };
      const shown = (el: Element) => {
        if (!el.checkVisibility({ visibilityProperty: true, opacityProperty: true })) return false;
        // Visually hidden text for screen readers.
        if (el.closest(".sr-only")) return false;
        const box = el.getBoundingClientRect();
        return box.width > 1 && box.height > 1;
      };
      const judge = (el: Element, color: string, label: string) => {
        const style = getComputedStyle(el);
        const size = parseFloat(style.fontSize);
        const large = size >= 24 || (size >= 18.66 && Number(style.fontWeight) >= 700);
        const bg = backgroundOf(el);
        const fg = rgba(color);
        fg[3] *= opacityOf(el);
        const value = ratio(over(fg, bg), bg);
        const need = large ? 3 : 4.5;
        if (value < need) found.add(`contrast ${value.toFixed(2)} < ${need}: ${label}`);
      };

      if (document.documentElement.scrollWidth > innerWidth) {
        found.add(`overflow: the page is ${document.documentElement.scrollWidth}px wide in ${innerWidth}px`);
      }

      // A modal covers the page: only what is inside it can be read and used.
      const scope = document.querySelector('[aria-modal="true"], dialog[open]') ?? document.body;

      for (const el of scope.querySelectorAll("*")) {
        if (el.closest("svg, option") || !shown(el)) continue;
        const style = getComputedStyle(el);
        const box = el.getBoundingClientRect();
        const field = el.matches("input:not([type=checkbox]):not([type=radio]), textarea, select");
        const control = el.matches("button, select, textarea, summary, input:not([type=hidden])");
        const disabled = el.closest(":disabled, [aria-disabled='true']") !== null;

        const ownText = [...el.childNodes].some((n) => n.nodeType === 3 && n.textContent?.trim());

        if (el.scrollWidth > el.clientWidth + 1 && el.clientWidth > 0 && !field) {
          if (style.overflowX === "auto" || style.overflowX === "scroll") {
            found.add(`overflow: ${name(el)} scrolls sideways by ${el.scrollWidth - el.clientWidth}px`);
          } else if (style.overflowX !== "visible" && style.textOverflow !== "ellipsis" && el.textContent?.trim()) {
            found.add(`clipped: ${name(el)}`);
          }
        }
        // Past the right edge with nothing to scroll it into view.
        if (box.right > innerWidth + 1 && (ownText || control)) {
          let held = false;
          for (let e = el.parentElement; e && e !== document.body; e = e.parentElement) {
            if (getComputedStyle(e).overflowX !== "visible" && e.getBoundingClientRect().right <= innerWidth + 1) {
              held = true;
              break;
            }
          }
          if (!held) found.add(`overflow: ${name(el)} ends at ${Math.round(box.right)}px of ${innerWidth}px`);
        }

        if (ownText || field) {
          if (parseFloat(style.fontSize) < MIN_TEXT_PX) {
            found.add(`small-text ${parseFloat(style.fontSize).toFixed(1)}px: ${name(el)}`);
          }
          const input = el as HTMLInputElement;
          const hasValue = !field || el.tagName === "SELECT" || input.value !== "";
          if (!disabled && hasValue) judge(el, style.color, name(el));
          if (!disabled && field && !hasValue && input.placeholder) {
            judge(el, getComputedStyle(el, "::placeholder").color, `placeholder of ${name(el)}`);
          }
        }

        if (innerWidth < NARROW && control) {
          // A checkbox or radio is pressed through its label.
          const target = el.matches("input[type=checkbox], input[type=radio]") ? (el.closest("label") ?? el) : el;
          const size = target.getBoundingClientRect();
          if (size.height < MIN_TARGET_PX - 0.5 || size.width < MIN_TARGET_PX - 0.5) {
            found.add(`target ${Math.round(size.width)}×${Math.round(size.height)}: ${name(target)}`);
          }
        }
      }
      return [...found];
    },
    { NARROW, MIN_TEXT_PX, MIN_TARGET_PX },
  );
}

/** Walks the page with Tab and asks every stop for a visible mark. */
export async function checkFocus(page: Page): Promise<string[]> {
  const found = new Set<string>();
  for (let i = 0; i < MAX_TAB_STOPS; i++) {
    await page.keyboard.press("Tab");
    const stop = await page.evaluate(() => {
      const el = document.activeElement;
      if (!el || el === document.body) return null;
      if (el.hasAttribute("data-shots-seen")) return "again" as const;
      el.setAttribute("data-shots-seen", "");
      const marked = (e: Element) => {
        const s = getComputedStyle(e);
        return (
          (s.outlineStyle !== "none" && parseFloat(s.outlineWidth) >= 1 && !/, 0\)$/.test(s.outlineColor)) ||
          s.boxShadow !== "none"
        );
      };
      const label = el.closest("label");
      if (marked(el) || (label && marked(label))) return "ok" as const;
      const text = (el.textContent || el.getAttribute("aria-label") || el.getAttribute("placeholder") || "").trim();
      return `focus: no visible ring on ${el.tagName.toLowerCase()} «${text.slice(0, 32)}»`;
    });
    if (stop === "again") break;
    if (stop && stop !== "ok") found.add(stop);
  }
  await page.evaluate(() => {
    document.querySelectorAll("[data-shots-seen]").forEach((e) => e.removeAttribute("data-shots-seen"));
    (document.activeElement as HTMLElement | null)?.blur();
  });
  return [...found];
}
