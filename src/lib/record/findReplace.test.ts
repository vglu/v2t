/** Card 155: find and replace in the data of a record. */
import { describe, expect, it } from "vitest";
import cases from "./findReplaceCases.json";
import { findInText, previewOf, replaceInText, replaceMatch } from "./findReplace";
import type { RecordPhrase } from "./record";

const spec = (find: string, caseSensitive = false, wholeWord = false) => ({
  find,
  caseSensitive,
  wholeWord,
});

describe("the shared rule (the same cases are run by Rust)", () => {
  for (const c of cases) {
    it(c.name, () => {
      const done = replaceInText(c.text, spec(c.find, c.caseSensitive, c.wholeWord), c.replace);
      expect(done).toEqual({ text: c.result, count: c.count });
    });
  }
});

describe("whole word", () => {
  it("does not take a part of a word in a russian text", () => {
    const text = "Кот сел на котлету, а скот ушёл. Кота нет.";
    const found = findInText(text, spec("кот", false, true));
    expect(found.map((m) => text.slice(m.from, m.to))).toEqual(["Кот"]);
  });

  it("does not use \\b, which does not see cyrillic letters as letters", () => {
    // With \b a russian word would never have a boundary inside it, and any match would be a whole word.
    expect(findInText("сковорода", spec("вор", false, true))).toEqual([]);
    expect(findInText("вор и вор", spec("вор", false, true))).toHaveLength(2);
  });

  it("treats a hyphenated word as one word", () => {
    expect(findInText("кто-то и кто", spec("кто", false, true))).toEqual([
      { from: 9, to: 12 },
    ]);
    expect(findInText("кто-то и кто", spec("кто-то", false, true))).toEqual([
      { from: 0, to: 6 },
    ]);
  });

  it("gives the places in the text as the page counts them, also after a pair of code units", () => {
    const text = "😀 кот";
    const [m] = findInText(text, spec("кот", false, true));
    expect(text.slice(m.from, m.to)).toBe("кот");
  });
});

describe("one match", () => {
  it("replaces only that place, and the replacement is literal", () => {
    const text = "кот и кот";
    const second = findInText(text, spec("кот"))[1];
    expect(replaceMatch(text, second, "$&$1")).toBe("кот и $&$1");
  });
});

describe("the preview", () => {
  const phrase = (id: number, startMs: number | null, text: string, kind = "speech"): RecordPhrase => ({
    id,
    kind: kind as "speech" | "lost",
    startMs,
    endMs: startMs === null ? null : startMs + 1_000,
    text,
    speakerId: null,
  });

  it("counts the matches before the replacement and keeps the time of the phrase", () => {
    const phrases = [
      phrase(1, 0, "Олег пришёл, Олег ушёл."),
      phrase(2, 5_000, "Никого."),
      phrase(3, 61_000, "олег!"),
    ];
    const preview = previewOf(phrases, spec("олег"));
    expect(preview.total).toBe(3);
    expect(preview.hits.map((h) => [h.phraseId, h.startMs, h.matches.length])).toEqual([
      [1, 0, 2],
      [3, 61_000, 1],
    ]);
  });

  it("does not look into a span that was not recognised", () => {
    const preview = previewOf([phrase(1, 0, "олег"), phrase(2, 1_000, "олег", "lost")], spec("олег"));
    expect(preview.total).toBe(1);
  });

  it("is empty for an empty search", () => {
    expect(previewOf([phrase(1, 0, "олег")], spec(""))).toEqual({ hits: [], total: 0 });
  });

  it("answers in under 300 ms on three hours of text", () => {
    // About 150 words a minute: 27 000 words in 3 h, phrases of about 14 words.
    const words = ["Олег", "сказал", "что", "котлета", "скот", "кот-баюн", "пришёл", "вчера", "и", "ушёл"];
    const phrases: RecordPhrase[] = [];
    for (let i = 0; i < 2_000; i += 1) {
      const text = Array.from({ length: 14 }, (_, j) => words[(i * 7 + j * 3) % words.length]).join(" ");
      phrases.push(phrase(i + 1, i * 5_400, text));
    }
    const chars = phrases.reduce((sum, p) => sum + p.text.length, 0);
    // Warm the JIT first: a cold first run under parallel load can spike well
    // past the budget though the real, warm answer is a few milliseconds.
    for (const query of ["олег", "кот", "и"]) {
      for (const wholeWord of [false, true]) {
        previewOf(phrases, spec(query, false, wholeWord));
      }
    }
    const timings: number[] = [];
    let total = 0;
    for (const query of ["олег", "кот", "и"]) {
      for (const wholeWord of [false, true]) {
        const began = performance.now();
        total += previewOf(phrases, spec(query, false, wholeWord)).total;
        timings.push(performance.now() - began);
      }
    }
    const slowest = Math.max(...timings);
    console.info(
      `find-replace preview: ${phrases.length} phrases, ${chars} characters, ` +
        `slowest of ${timings.length} runs ${slowest.toFixed(1)} ms ` +
        `(${timings.map((t) => t.toFixed(1)).join(", ")}), ${total} matches`,
    );
    expect(total).toBeGreaterThan(0);
    expect(slowest).toBeLessThan(300);
  });
});
