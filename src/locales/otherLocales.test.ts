/**
 * Card 109: de, es, fr, pl and pt hold the same keys, {{variables}} and tags as en, no empty value,
 * no English text left as it is, and none of the words that `docs/glossary-ui.md` keeps out of ru and uk
 * (transcription, recognition, «app», cloud), in the words of each language.
 * Quality by native speakers: not checked (the texts are machine-made).
 */
import { describe, expect, it } from "vitest";

type Tree = { [key: string]: string | Tree };

const LANGS = ["de", "es", "fr", "pl", "pt"] as const;
const files = import.meta.glob<Tree>("./{en,de,es,fr,pl,pt}/*.json", { eager: true, import: "default" });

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
    const match = file.match(/^\.\/(\w+)\/(\w+)\.json$/);
    if (match?.[1] === lang) flatten(tree, match[2], out);
  }
  return out;
}

const en = locale("en");

/** Keys whose value of more than 3 words may equal en: only names, commands and units. Give a reason with each. */
const SAME_AS_EN_ALLOWED: string[] = [
  // Names, formats and units that every language writes alike (the size of the model files).
  "settings.local_whisper.model_option",
  // Only the names of three graphics standards and the makers of video cards.
  "settings.local_whisper.accel.vulkan",
];

/** Words of each language that the glossary keeps out (the equivalents of «распознавание», «транскрипция», «приложение», «облако»). */
const FORBIDDEN: Record<(typeof LANGS)[number], RegExp> = {
  de: /(?<![\p{L}])(transkri\p{L}*|transkribi\p{L}*|apps?|anwendung\p{L}*|cloud\p{L}*)(?![\p{L}])/iu,
  es: /(?<![\p{L}])(transcrip\p{L}*|transcrib\p{L}*|reconocimiento|aplicaci\p{L}*|apps?|nube)(?![\p{L}])/iu,
  fr: /(?<![\p{L}])(transcri\p{L}*|reconnaissance|application\p{L}*|apps?|cloud|nuage)(?![\p{L}])/iu,
  pl: /(?<![\p{L}])(transkrypcj\p{L}*|transkrybow\p{L}*|rozpoznawani\p{L}*|aplikacj\p{L}*|apps?|chmur\p{L}*)(?![\p{L}])/iu,
  pt: /(?<![\p{L}])(transcri\p{L}*|reconhecimento|aplicativo\p{L}*|aplica\p{L}*|apps?|nuvem)(?![\p{L}])/iu,
};

/** Small English words that none of the five languages use: a text holding them was left untranslated. */
const ENGLISH = /(?<![\p{L}\d._-])(the|and|your|with|from|this|that|you|are|not)(?![\p{L}\d._-])/u;

const words = (value: string) => value.split(/\s+/).filter((w) => /\p{L}/u.test(w)).length;
const placeholders = (value: string) =>
  [...value.matchAll(/\{\{\s*([^}]*?)\s*\}\}/g)].map((m) => m[1]).sort().join();
const tags = (value: string) => [...value.matchAll(/<\/?[a-z0-9]+>/gi)].map((m) => m[0]).sort().join();
/** Text a person reads: no {{variables}}, <code>commands</code>, tags, or addresses. */
const prose = (value: string) =>
  value
    .replace(/<code>.*?<\/code>/g, " ")
    .replace(/\{\{[^}]*\}\}/g, " ")
    .replace(/<\/?[a-z0-9]+>/gi, " ")
    .replace(/https?:\/\/\S+/g, " ");

describe("card 109: the English catalog is the source", () => {
  it("is whole", () => {
    expect(Object.keys(en).length).toBeGreaterThan(1000);
  });
});

for (const lang of LANGS) {
  describe(`card 109: ${lang}`, () => {
    const tr = locale(lang);

    it("has the same keys as en, no more and no less", () => {
      const missing = Object.keys(en).filter((key) => !(key in tr));
      const extra = Object.keys(tr).filter((key) => !(key in en));
      expect({ missing: missing.slice(0, 20), extra: extra.slice(0, 20), count: missing.length + extra.length }).toEqual({
        missing: [],
        extra: [],
        count: 0,
      });
    });

    it("has no empty value", () => {
      expect(Object.keys(tr).filter((key) => tr[key].trim() === "")).toEqual([]);
    });

    it("has the same {{variables}} and tags as en", () => {
      const bad = Object.keys(en)
        .filter((key) => key in tr)
        .filter((key) => placeholders(tr[key]) !== placeholders(en[key]) || tags(tr[key]) !== tags(en[key]));
      expect(bad).toEqual([]);
    });

    it("has no long value copied from en", () => {
      const bad = Object.keys(tr).filter(
        (key) => words(prose(tr[key])) > 3 && tr[key] === en[key] && !SAME_AS_EN_ALLOWED.includes(key),
      );
      expect(bad).toEqual([]);
    });

    it("leaves no English sentence in a text", () => {
      const bad = Object.keys(tr).filter((key) => ENGLISH.test(prose(tr[key])) && !SAME_AS_EN_ALLOWED.includes(key));
      expect(bad).toEqual([]);
    });

    it("does not use the words the glossary keeps out", () => {
      const bad = Object.keys(tr)
        .filter((key) => FORBIDDEN[lang].test(prose(tr[key])))
        .map((key) => `${key}: ${prose(tr[key]).match(FORBIDDEN[lang])?.[0]}`);
      expect(bad).toEqual([]);
    });
  });
}
