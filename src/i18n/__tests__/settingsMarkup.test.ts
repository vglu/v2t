// Card 71: a settings text with markup printed through plain `t()` shows raw tags.
import { describe, expect, it } from "vitest";
import panel from "../../components/SettingsPanel.tsx?raw";

const locales = import.meta.glob<Record<string, unknown>>(
  "../../locales/*/settings.json",
  { eager: true, import: "default" },
);

function markupKeys(node: Record<string, unknown>, prefix = ""): string[] {
  return Object.entries(node).flatMap(([key, value]) => {
    const path = prefix + key;
    if (typeof value === "string") {
      return /<\/?[a-z][a-z0-9]*\s*\/?>/i.test(value) ? [path] : [];
    }
    return markupKeys(value as Record<string, unknown>, `${path}.`);
  });
}

describe("settings texts with markup", () => {
  it("covers all 8 locales", () => {
    expect(Object.keys(locales)).toHaveLength(8);
  });

  it("are never printed through plain t()", () => {
    const printed = new Set(
      Array.from(panel.matchAll(/\bt\(\s*["'`]([\w.]+)["'`]/g), (m) => m[1]),
    );
    const raw = Object.entries(locales).flatMap(([file, texts]) =>
      markupKeys(texts)
        .filter((key) => printed.has(key))
        .map((key) => `${file.split("/").at(-2)}: ${key}`),
    );
    expect(raw).toEqual([]);
  });
});
