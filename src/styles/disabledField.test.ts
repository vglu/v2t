/**
 * Card 216: a field that is shown but cannot be changed (the language of a record that has begun)
 * stays readable in both looks: full ink over panel2 (4.5:1 is held by tokens.contrast.test.ts),
 * and tells itself apart by a dashed edge and the cursor, not by fading.
 */
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const css = readFileSync("src/App.css", "utf8");

describe("a disabled select", () => {
  const start = css.indexOf("select:disabled {");
  const rule = start < 0 ? "" : css.slice(start, css.indexOf("}", start));
  it("has its own rule", () => expect(start).toBeGreaterThan(-1));
  it("keeps the ink, not a faded colour", () => {
    expect(rule).toMatch(/color:\s*var\(--ink\)/);
    expect(rule).toMatch(/-webkit-text-fill-color:\s*var\(--ink\)/);
    expect(rule).not.toMatch(/opacity:\s*0?\.\d/);
  });
  it("lies on panel2 with a dashed edge", () => {
    expect(rule).toMatch(/background:\s*var\(--panel2\)/);
    expect(rule).toMatch(/border-style:\s*dashed/);
  });
});
