import { describe, expect, it } from "vitest";

type Tree = { [key: string]: string | Tree };

const files = import.meta.glob<Tree>("./{en,ru,uk}/*.json", { eager: true, import: "default" });

function flatten(tree: Tree, prefix: string, out: Record<string, string>) {
  for (const [key, value] of Object.entries(tree)) {
    const path = `${prefix}.${key}`;
    if (typeof value === "string") out[path] = value;
    else flatten(value, path, out);
  }
}

/** `{ "queue.btn.start": "…" }` for one language. */
function locale(lang: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [file, tree] of Object.entries(files)) {
    const match = file.match(/^\.\/(\w+)\/(\w+)\.json$/);
    if (match?.[1] === lang) flatten(tree, match[2], out);
  }
  return out;
}

const en = locale("en");
const ru = locale("ru");
const uk = locale("uk");

/** Keys whose uk value may hold ы э ъ ё. Add a reason with every entry. */
const RUSSIAN_LETTERS_ALLOWED: string[] = [];

/** Keys whose uk value of more than 3 words may equal en or ru. */
const SAME_AS_SOURCE_ALLOWED: string[] = [
  // Only names and the unit «МБ», which ru and uk write alike (card 115).
  "onboarding.local_step.model_option",
  "settings.local_whisper.model_option",
];

const words = (value: string) => value.split(/\s+/).filter((w) => /\p{L}/u.test(w)).length;

const placeholders = (value: string) =>
  [...value.matchAll(/\{\{\s*([^}]*?)\s*\}\}/g)].map((m) => m[1]).sort();

describe("card 93: uk locale", () => {
  it("has no letters that Ukrainian does not use", () => {
    const bad = Object.keys(uk).filter(
      (key) => /[ыэъё]/i.test(uk[key]) && !RUSSIAN_LETTERS_ALLOWED.includes(key),
    );
    expect(bad).toEqual([]);
  });

  it("has no long value copied from en or ru", () => {
    const bad = Object.keys(uk).filter(
      (key) =>
        words(uk[key]) > 3 &&
        (uk[key] === en[key] || uk[key] === ru[key]) &&
        !SAME_AS_SOURCE_ALLOWED.includes(key),
    );
    expect(bad).toEqual([]);
  });

  it("has the same keys as en", () => {
    expect(Object.keys(uk).sort()).toEqual(Object.keys(en).sort());
  });

  it("has the same {{…}} placeholders as en", () => {
    expect(Object.keys(en).length).toBeGreaterThan(0);
    const bad = Object.keys(en).filter(
      (key) => placeholders(uk[key] ?? "").join() !== placeholders(en[key]).join(),
    );
    expect(bad).toEqual([]);
  });
});
