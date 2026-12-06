/**
 * Card 107: contrast of the token pairs in all four looks (AA: text 4.5:1, borders, icons and the
 * focus ring 3:1). Reads `tokens.css`, the only place where colours are written. What is drawn
 * from a gradient or a picture cannot be reached here; `npm run check:a11y` measures the page.
 */
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

type Rgba = [number, number, number, number];

const css = readFileSync("src/styles/tokens.css", "utf8");

function block(skin: string, mode: string): Record<string, string> {
  const header = `[data-skin="${skin}"][data-mode="${mode}"]`;
  const start = css.indexOf(`${header} {`);
  const body = css.slice(css.indexOf("{", start) + 1, css.indexOf("}", start));
  const vars: Record<string, string> = {};
  for (const [, name, value] of body.matchAll(/--([a-z0-9-]+):\s*([^;]+);/g)) vars[name] = value.trim();
  return vars;
}

function parse(value: string): Rgba {
  const short = value.match(/^#([0-9a-f])([0-9a-f])([0-9a-f])$/i);
  if (short) return parse(`#${short[1]}${short[1]}${short[2]}${short[2]}${short[3]}${short[3]}`);
  const hex = value.match(/^#([0-9a-f]{6})$/i);
  if (hex) {
    const n = parseInt(hex[1], 16);
    return [(n >> 16) & 255, (n >> 8) & 255, n & 255, 1];
  }
  const fn = value.match(/^rgb\(\s*(\d+)\s+(\d+)\s+(\d+)\s*(?:\/\s*([\d.]+))?\s*\)$/);
  if (fn) return [Number(fn[1]), Number(fn[2]), Number(fn[3]), fn[4] === undefined ? 1 : Number(fn[4])];
  throw new Error(`Unknown colour ${value}`);
}

const over = (top: Rgba, under: Rgba): Rgba => {
  const a = top[3];
  return [0, 1, 2].map((i) => top[i] * a + under[i] * (1 - a)).concat(1) as Rgba;
};
const lum = (c: Rgba) => {
  const f = (v: number) => ((v /= 255) <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
  return 0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2]);
};
const ratio = (a: Rgba, b: Rgba) => {
  const [hi, lo] = [lum(a), lum(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
};

const looks = [
  ["paper", "light"],
  ["paper", "dark"],
  ["studio", "light"],
  ["studio", "dark"],
] as const;

/** Surfaces a text or a mark can lie on. */
const SURFACES = ["bg", "panel", "panel2", "sheet"];

describe.each(looks)("tokens contrast: %s %s", (skin, mode) => {
  const v = block(skin, mode);
  const c = (name: string, under?: Rgba) => {
    const color = parse(v[name]);
    return under ? over(color, under) : color;
  };
  const panel = c("panel");

  const text: Array<[string, string, string, Rgba?]> = [];
  for (const s of SURFACES) {
    text.push(["ink", s, "text"], ["muted", s, "hint and secondary text"], ["accent", s, "link and accent text"]);
  }
  text.push(
    ["ok", "ok-bg", "success notice"],
    ["warn", "warn-bg", "warning notice"],
    ["bad", "bad-bg", "error notice"],
    ["on", "accent", "main button"],
    ["on-mark", "mark", "marker"],
    // Tinted fields: a translucent tint over the panel.
    ["accent", "tint", "text on the tint", panel],
    ["ink", "tint", "text on the tint", panel],
    ["muted", "tint", "hint on the tint", panel],
    // Status words as text on the surface (not only as a mark).
    ["ok", "panel", "success as text"],
    ["warn", "panel", "warning as text"],
    ["bad", "panel", "error as text"],
    // The hint of a field (`::placeholder` is `--muted`, a field is `--sheet`).
    ["muted", "sheet", "placeholder on the field"],
    // Other words on a notice.
    ["ink", "ok-bg", "text on a success notice"],
    ["ink", "warn-bg", "text on a warning notice"],
    ["ink", "bad-bg", "text on an error notice"],
    ["muted", "ok-bg", "hint on a success notice"],
    ["muted", "warn-bg", "hint on a warning notice"],
    ["muted", "bad-bg", "hint on an error notice"],
    ["accent", "ok-bg", "link on a success notice"],
    ["accent", "warn-bg", "link on a warning notice"],
    ["accent", "bad-bg", "link on an error notice"],
  );
  it.each(text)("%s on %s is at least 4.5:1 (%s)", (fg, bg, _what, under) => {
    const ground = c(bg, under ?? panel);
    // Notices and tints lie on a surface, not on nothing.
    expect(ratio(c(fg, ground), ground)).toBeGreaterThanOrEqual(4.5);
  });

  const marks: Array<[string, string, string]> = [];
  for (const s of ["bg", "panel", "sheet"]) {
    marks.push(["edge", s, "border of a field"], ["accent", s, "focus ring"]);
  }
  marks.push(["ok", "panel", "success mark"], ["warn", "panel", "warning mark"], ["bad", "panel", "error mark"]);
  it.each(marks)("%s on %s is at least 3:1 (%s)", (fg, bg, _what) => {
    expect(ratio(c(fg), c(bg, panel))).toBeGreaterThanOrEqual(3);
  });

  // WCAG does not hold inactive controls to AA, but the words of one must stay readable (ADR 0003): 3:1.
  it("a disabled button (`opacity: 0.5`): ink over the panel is at least 3:1", () => {
    const faded = over([...parse(v.ink).slice(0, 3), 0.5] as Rgba, panel);
    expect(ratio(faded, panel)).toBeGreaterThanOrEqual(3);
  });
  it("a disabled main button (muted on panel2) is at least 3:1", () => {
    expect(ratio(c("muted"), c("panel2", panel))).toBeGreaterThanOrEqual(3);
  });

  it("the overlay of a drop: its words (ink on panel) and its shape (panel on the dimmed page)", () => {
    // `.drop-overlay p` is a panel with a dashed accent edge, laid over the scrim (see App.css).
    // In a light look the light panel stands out of the dark scrim; in a dark look the bright edge does.
    expect(ratio(c("ink"), panel)).toBeGreaterThanOrEqual(4.5);
    const dimmed = over(c("scrim"), c("bg"));
    expect(Math.max(ratio(panel, dimmed), ratio(c("accent"), dimmed))).toBeGreaterThanOrEqual(3);
  });
});
