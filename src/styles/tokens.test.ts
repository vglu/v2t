/** Card 94: every pair of colour tokens is readable, and no colour lives outside the tokens. */
import { describe, expect, it } from "vitest";
import appCss from "../App.css?raw";
import tokensCss from "./tokens.css?raw";

type Rgb = [number, number, number, number];

function parse(value: string): Rgb {
  const hex = /^#([0-9a-f]{6})$/i.exec(value);
  if (hex) {
    const n = parseInt(hex[1], 16);
    return [n >> 16, (n >> 8) & 255, n & 255, 1];
  }
  if (value === "#fff") return [255, 255, 255, 1];
  const fn = /^rgb\((\d+) (\d+) (\d+)(?: \/ ([\d.]+))?\)$/.exec(value);
  if (fn) return [Number(fn[1]), Number(fn[2]), Number(fn[3]), fn[4] ? Number(fn[4]) : 1];
  throw new Error(`Unknown colour: ${value}`);
}

function over(top: Rgb, under: Rgb): Rgb {
  const mix = (i: 0 | 1 | 2) => top[i] * top[3] + under[i] * (1 - top[3]);
  return [mix(0), mix(1), mix(2), 1];
}

function ratio(a: Rgb, b: Rgb): number {
  const lum = (c: Rgb) => {
    const f = (v: number) => ((v /= 255) <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
    return 0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2]);
  };
  const [hi, lo] = [lum(a), lum(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

function palette(skin: string, mode: string): Record<string, string> {
  const block = new RegExp(`\\[data-skin="${skin}"\\]\\[data-mode="${mode}"\\][^{]*\\{([^}]*)\\}`).exec(tokensCss);
  if (!block) throw new Error(`No palette ${skin}/${mode}`);
  return Object.fromEntries(
    [...block[1].matchAll(/--([\w-]+):\s*((?:#|rgb\()[^;]*);/g)].map((m) => [m[1], m[2].trim()]),
  );
}

const SURFACES = ["bg", "panel", "panel2", "sheet"];
const TEXTS = ["ink", "muted", "accent", "ok", "warn", "bad"];
/** Text on a filled or tinted area; a translucent area lies on the sheet. */
const FILLED: Array<[string, string]> = [
  ["on", "accent"],
  ["on-mark", "mark"],
  ["ink", "tint"],
  ["accent", "tint"],
  ["ink", "ok-bg"],
  ["ok", "ok-bg"],
  ["ink", "warn-bg"],
  ["warn", "warn-bg"],
  ["ink", "bad-bg"],
  ["bad", "bad-bg"],
];

describe.each([
  ["paper", "light"],
  ["paper", "dark"],
  ["studio", "light"],
  ["studio", "dark"],
])("%s %s", (skin, mode) => {
  const colour = (name: string) => {
    const value = palette(skin, mode)[name];
    if (!value) throw new Error(`No token --${name}`);
    return parse(value);
  };

  it("text is at least 4.5:1", () => {
    const low: string[] = [];
    for (const bg of SURFACES) {
      for (const fg of TEXTS) {
        const value = ratio(colour(fg), colour(bg));
        if (value < 4.5) low.push(`${fg} on ${bg}: ${value.toFixed(2)}`);
      }
    }
    for (const [fg, area] of FILLED) {
      const value = ratio(colour(fg), over(colour(area), colour("sheet")));
      if (value < 4.5) low.push(`${fg} on ${area}: ${value.toFixed(2)}`);
    }
    expect(low).toEqual([]);
  });

  it("field borders and the focus ring are at least 3:1", () => {
    const low: string[] = [];
    for (const bg of SURFACES) {
      for (const line of ["edge", "accent"]) {
        const value = ratio(colour(line), colour(bg));
        if (value < 3) low.push(`${line} on ${bg}: ${value.toFixed(2)}`);
      }
    }
    expect(low).toEqual([]);
  });
});

it("the application styles take every colour from the tokens", () => {
  expect(appCss.length).toBeGreaterThan(1000);
  const literal = /#[0-9a-f]{3,8}\b|\b(?:rgba?|hsla?)\(|\b(?:white|black)\b(?!-)/gi;
  const found = appCss.replace(/\/\*[\s\S]*?\*\//g, "").replace(/white-space/g, "").match(literal) ?? [];
  expect(found).toEqual([]);
});

it("every var(--x) in the sources names a token", () => {
  const sources = import.meta.glob(["../**/*.{ts,tsx,css}", "!../**/*.test.{ts,tsx}"], {
    query: "?raw",
    import: "default",
    eager: true,
  }) as Record<string, string>;
  expect(Object.keys(sources).length).toBeGreaterThan(20);
  const tokens = new Set([...tokensCss.matchAll(/(--[\w-]+)\s*:/g)].map((m) => m[1]));
  const unknown = Object.entries(sources).flatMap(([file, text]) =>
    [...text.matchAll(/var\(\s*(--[\w-]+)/g)].filter((m) => !tokens.has(m[1])).map((m) => `${file}: ${m[1]}`),
  );
  expect(unknown).toEqual([]);
});

it("nothing is set smaller than 12px", () => {
  const sizes = [...appCss.matchAll(/font(?:-size)?:\s*(?:\d{3} )?([\d.]+)px/g)].map((m) => Number(m[1]));
  expect(sizes.filter((size) => size < 12)).toEqual([]);
  expect(appCss).not.toMatch(/font-size:\s*[\d.]+r?em/);
});
