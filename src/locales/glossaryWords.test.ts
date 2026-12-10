/**
 * Card 108 (round 2): the words of `docs/glossary-ui.md` («Not to be used», block «Forbidden words»)
 * do not stand in the texts of the new screens in ru and uk. The new screens are found as in
 * `noLiterals.test.ts` (App, components, components/shell); a key counts as "used by them" when
 * its path stands in their code as a string (a template `a.${x}.b` stands for every `a.*.b`).
 */
import { describe, expect, it } from "vitest";

type Tree = { [key: string]: string | Tree };

const sources = import.meta.glob<string>(
  [
    "../App.tsx",
    "../components/*.tsx",
    "../components/shell/*.tsx",
    "../components/shell/*.ts",
    "../lib/errorCatalog.ts",
    "../lib/settingsCatalog.ts",
    "!../**/*.test.ts",
    "!../**/*.test.tsx",
  ],
  { eager: true, query: "?raw", import: "default" },
);
const glossary = Object.values(
  import.meta.glob<string>("../../docs/glossary-ui.md", { eager: true, query: "?raw", import: "default" }),
)[0];
const files = import.meta.glob<Tree>("./{ru,uk}/*.json", { eager: true, import: "default" });

/** What is left of the old windows (card 110 removed the windows themselves): a notice with old words. */
export const OLD_WINDOWS = ["components/SettingsNotices.tsx"];

/** All of Help is on the new screens; HelpSheet builds its keys from the id of a section, so they are not found as strings. */
const ALWAYS_SHOWN = /^help\./;

function flatten(tree: Tree, prefix: string, out: Record<string, string>) {
  for (const [key, value] of Object.entries(tree)) {
    const path = prefix ? `${prefix}.${key}` : key;
    if (typeof value === "string") out[path] = value;
    else flatten(value, path, out);
  }
}
/** `{ "settings.screen.x": "…" }` for one language. */
function locale(lang: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [file, tree] of Object.entries(files)) {
    const m = file.match(/^\.\/(\w+)\/(\w+)\.json$/);
    if (m?.[1] === lang) flatten(tree, m[2], out);
  }
  return out;
}

/** Patterns of the key paths that the code of the new screens writes down. */
export function usedPatterns(codes: Record<string, string>): RegExp[] {
  const found = new Set<string>();
  for (const [file, text] of Object.entries(codes)) {
    if (OLD_WINDOWS.some((old) => file.endsWith(old))) continue;
    for (const m of text.matchAll(/(["'`])((?:\\.|(?!\1)[^\\\n])*)\1/g)) {
      const raw = m[2].replace(/^\w+:/, "").replace(/\$\{[^}]*\}/g, "*");
      if (!/^[A-Za-z_][\w.*-]*$/.test(raw)) continue;
      if (raw.startsWith("*")) continue;
      found.add(raw);
    }
  }
  return [...found].map((p) => new RegExp(`^${p.replace(/[.+?^${}()|[\]\\]/g, "\\$&").replace(/\*/g, ".*")}$`));
}

/** The key as the code writes it: without the namespace and the plural suffix (card 131). */
export function spoken(key: string): string {
  return key.replace(/^\w+?\./, "").replace(/_(zero|one|two|few|many|other)$/, "");
}

function forbidden(lang: string): { words: RegExp[]; except: string[] } {
  const block = glossary.replace(/\r\n/g, "\n").match(/```forbidden\n([\s\S]*?)```/)?.[1] ?? "";
  const line = (name: string) =>
    (block.split("\n").find((l) => l.startsWith(`${name}:`)) ?? "").slice(name.length + 1).split(" | ").map((s) => s.trim()).filter(Boolean);
  return {
    words: line(lang).map((src) => new RegExp(`(?<![\\p{L}])(?:${src})`, "iu")),
    except: line(`except-${lang}`),
  };
}

export function forbiddenIn(value: string, lang: string): string[] {
  const { words, except } = forbidden(lang);
  let text = value.replace(/<\/?[a-z][^>]*>/gi, "");
  for (const phrase of except) text = text.replace(new RegExp(phrase.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "giu"), " ");
  return words.flatMap((re) => text.match(new RegExp(re.source, "giu")) ?? []);
}

describe("card 108: the words of the glossary", () => {
  it("reads the list from the doc and finds the new screens", () => {
    expect(forbidden("ru").words.length).toBeGreaterThan(3);
    expect(forbidden("uk").words.length).toBeGreaterThan(3);
    const names = Object.keys(sources);
    for (const must of ["SettingsScreen", "RestSettings", "SummaryView", "QueuePanel"]) {
      expect(names.some((n) => n.includes(must)), must).toBe(true);
    }
    expect(usedPatterns(sources).length).toBeGreaterThan(300);
  });

  it("sees the keys of the settings catalog and of plural forms (card 131)", () => {
    const patterns = usedPatterns(sources);
    for (const key of ["settings.catalog.outputDir.label", "queue.table.playlist_header_few"]) {
      expect(patterns.some((re) => re.test(spoken(key))), key).toBe(true);
    }
  });

  it("sees a forbidden word in a text", () => {
    expect(forbiddenIn("Модель распознавания и транскрипт", "ru")).toEqual(["распознавания", "транскрипт"]);
    expect(forbiddenIn("Зупинити транскрипцію у теці", "uk")).toEqual(["транскрипцію", "теці"]);
    expect(forbiddenIn("Расшифровка и текст", "ru")).toEqual([]);
    expect(forbiddenIn("Текст у папці", "uk")).toEqual([]);
  });

  it("explicit list of the old windows exists on the disk", () => {
    const all = import.meta.glob("../components/*.tsx", { eager: false });
    for (const old of OLD_WINDOWS) expect(Object.keys(all).some((f) => f.endsWith(old.replace("components", ""))), old).toBe(true);
  });

  for (const lang of ["ru", "uk"]) {
    it(`${lang}: no forbidden word in a text that the new screens show`, () => {
      const patterns = usedPatterns(sources);
      const found = Object.entries(locale(lang))
        .filter(([key]) => ALWAYS_SHOWN.test(key) || patterns.some((re) => re.test(spoken(key))))
        .map(([key, value]) => [key, forbiddenIn(value, lang)] as const)
        .filter(([, words]) => words.length > 0)
        .map(([key, words]) => `${key}: ${words.join(", ")}`);
      expect(found).toEqual([]);
    });
  }
});
