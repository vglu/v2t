/**
 * Card 108: a Russian or Ukrainian text holds no English words, except names of services and
 * programs, file formats and technical tokens (the list below, each with its reason).
 * `ui-shots/latin.spec.ts` does the same on the rendered screens.
 */
import { describe, expect, it } from "vitest";
import { LATIN_ALLOWED_BY_KEY, isLatinAllowed, stripAllowedPhrases } from "../../ui-shots/latinAllowed";

type Tree = { [key: string]: string | Tree };
const files = import.meta.glob<Tree>("./{ru,uk}/*.json", { eager: true, import: "default" });

function flatten(tree: Tree, prefix: string, out: Record<string, string>) {
  for (const [key, value] of Object.entries(tree)) {
    const path = `${prefix}.${key}`;
    if (typeof value === "string") out[path] = value;
    else flatten(value, path, out);
  }
}

function locale(lang: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [file, tree] of Object.entries(files)) {
    const m = file.match(/^\.\/(\w+)\/(\w+)\.json$/);
    if (m?.[1] === lang) flatten(tree, m[2], out);
  }
  return out;
}

/** Keys whose value is a template or an example, not text a person reads. Add a reason with each. */
const SKIP_KEYS: Array<[RegExp, string]> = [
  [/(^|[._])(example|example_host|example_folder|placeholder)$/, "examples of what to type"],
  [/\.js_runtimes_(tip|hint)$/, "quotes the English message that yt-dlp itself prints"],
  [/(^|\.)pricing_url$/, "an address"],
];

export function latinWords(value: string, key = ""): string[] {
  const text = stripAllowedPhrases(value)
    .replace(/Video to Text/g, " ")
    .replace(/\{\{[^}]*\}\}/g, " ")
    .replace(/<\/?[a-z][^>]*>/gi, " ")
    .replace(/https?:\/\/\S+/g, " ")
    .replace(/\{[a-z_]+\}/g, " ");
  const byKey = LATIN_ALLOWED_BY_KEY.filter(([keyRe]) => keyRe.test(key));
  return (text.match(/\/?[A-Za-z][A-Za-z0-9.+_/-]*[A-Za-z0-9]|[A-Za-z]{2,}/g) ?? []).filter(
    (w) => !isLatinAllowed(w) && !byKey.some(([, wordRe]) => wordRe.test(w)),
  );
}

describe("card 108: the list of allowed Latin words is narrow", () => {
  it("does not let ordinary English words through", () => {
    expect(latinWords("Auto install main settings text audio real-time follow-up English issue")).toEqual([
      "Auto", "install", "main", "settings", "text", "audio", "real-time", "follow-up", "English", "issue",
    ]);
  });
  it("lets names, formats and the label of a speaker through", () => {
    expect(latinWords("Whisper, ffmpeg, SRT и Person 1 / Person 2 в {{name}}")).toEqual([]);
  });
  it("gives every by-key exception a reason", () => {
    for (const [, , reason] of LATIN_ALLOWED_BY_KEY) expect(reason.length).toBeGreaterThan(10);
  });
});

describe("card 108: ru and uk have no English words", () => {
  for (const lang of ["ru", "uk"]) {
    it(`${lang}`, () => {
      const catalog = locale(lang);
      expect(Object.keys(catalog).length).toBeGreaterThan(500);
      const found = Object.entries(catalog)
        .filter(([key]) => !SKIP_KEYS.some(([re]) => re.test(key)))
        .map(([key, value]) => [key, latinWords(value, key)] as const)
        .filter(([, words]) => words.length > 0)
        .map(([key, words]) => `${key}: ${words.join(" ")}`);
      expect(found).toEqual([]);
    });
  }
});
