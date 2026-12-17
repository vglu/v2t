/** Card 159: the comparison "was / is" of two texts of a record. */
import { describe, expect, it } from "vitest";
import {
  type BodyPhrase,
  type DocBody,
  compareBodies,
  wordDiff,
} from "./versions";

const label = (n: number) => `Speaker ${n}`;

function body(
  phrases: Array<Partial<BodyPhrase> & { id: number; text: string }>,
  speakers: DocBody["speakers"] = [],
  original = false,
): DocBody {
  return {
    original,
    speakers,
    phrases: phrases.map((p) => ({
      kind: "speech",
      startMs: p.id * 1000,
      endMs: p.id * 1000 + 900,
      speakerId: null,
      sources: [[1, p.id - 1]],
      ...p,
    })),
  };
}

describe("words, not letters", () => {
  it("shows a changed russian word as one removed and one added word", () => {
    const parts = wordDiff("Он пришёл домой вечером.", "Он ушёл домой вечером.");
    expect(parts.filter((p) => p.kind === "removed").map((p) => p.text)).toEqual(["пришёл"]);
    expect(parts.filter((p) => p.kind === "added").map((p) => p.text)).toEqual(["ушёл"]);
    // Nothing is lost: the unchanged text reads on.
    expect(parts.filter((p) => p.kind !== "added").map((p) => p.text).join("")).toBe(
      "Он пришёл домой вечером.",
    );
    expect(parts.filter((p) => p.kind !== "removed").map((p) => p.text).join("")).toBe(
      "Он ушёл домой вечером.",
    );
  });

  it("does not split a word that shares letters with its neighbour", () => {
    const parts = wordDiff("пришли гости", "пришёл гость");
    const removed = parts.filter((p) => p.kind === "removed").map((p) => p.text);
    const added = parts.filter((p) => p.kind === "added").map((p) => p.text);
    expect(removed).toEqual(["пришли", "гости"]);
    expect(added).toEqual(["пришёл", "гость"]);
  });

  it("a sign is a token of its own", () => {
    const parts = wordDiff("Да, конечно", "Да. Конечно");
    expect(parts.filter((p) => p.kind === "added").map((p) => p.text).join("")).toContain("Конечно");
    expect(parts.filter((p) => p.kind === "removed").map((p) => p.text).join("")).toContain("конечно");
  });
});

describe("two versions of one document, joined by the number of the phrase", () => {
  it("lists only the phrases that differ, with the time of each", () => {
    const was = body([
      { id: 1, text: "Hello there." },
      { id: 2, text: "How are you?" },
      { id: 3, text: "Fine." },
    ]);
    const is = body([
      { id: 1, text: "Hello there." },
      { id: 2, text: "How do you do?" },
      { id: 3, text: "Fine." },
    ]);
    const out = compareBodies(was, is, label);
    expect(out.texts).toEqual([
      { anchor: 2, startMs: 2000, before: "How are you?", after: "How do you do?" },
    ]);
    expect(out.speakers).toEqual([]);
    expect(out.first).toEqual({ anchor: 2, startMs: 2000 });
  });

  it("a phrase that is only in one of them is an addition or a removal", () => {
    const was = body([
      { id: 1, text: "One." },
      { id: 2, text: "Two." },
    ]);
    const is = body([
      { id: 1, text: "One." },
      { id: 3, text: "Three." },
    ]);
    const out = compareBodies(was, is, label);
    expect(out.texts.map((t) => [t.before, t.after])).toEqual([
      ["Two.", ""],
      ["", "Three."],
    ]);
  });

  it("a space that differs is not a difference; a lost span is not compared", () => {
    const was = body([
      { id: 1, text: "A  b" },
      { id: 2, text: "", kind: "lost" },
    ]);
    const is = body([
      { id: 1, text: "A b " },
      { id: 2, text: "[lost]", kind: "lost" },
    ]);
    expect(compareBodies(was, is, label).texts).toEqual([]);
  });

  it("lists the change of a speaker apart, by the name the person sees", () => {
    const speakers = (second: string | null) => [
      { id: 1, name: null, ordinal: 1 },
      { id: 2, name: second, ordinal: 2 },
    ];
    const was = body(
      [
        { id: 1, text: "Hi.", speakerId: 1 },
        { id: 12, text: "Yes.", speakerId: 2, startMs: 723_000 },
      ],
      speakers(null),
    );
    const is = body(
      [
        { id: 1, text: "Hi.", speakerId: 1 },
        { id: 12, text: "Yes.", speakerId: 2, startMs: 723_000 },
      ],
      speakers("Олег"),
    );
    const out = compareBodies(was, is, label);
    expect(out.texts).toEqual([]);
    expect(out.speakers).toEqual([
      { anchor: 12, startMs: 723_000, from: "Speaker 2", to: "Олег" },
    ]);
    expect(out.speakerTally).toEqual([{ from: "Speaker 2", to: "Олег", count: 1 }]);
    expect(out.first).toEqual({ anchor: 12, startMs: 723_000 });
  });
});

describe("the original, joined through the sources", () => {
  const original = body(
    [
      { id: 1, text: "Hello there.", sources: [[7, 0]] },
      { id: 2, text: "How are you?", sources: [[7, 1]] },
      { id: 3, text: "Fine.", sources: [[7, 2]] },
    ],
    [],
    true,
  );

  it("sees a phrase that was split, though its number is new", () => {
    const now = body([
      { id: 1, text: "Hello", sources: [[7, 0]] },
      { id: 4, text: "there.", sources: [[7, 0]], startMs: 500 },
      { id: 2, text: "How are you?", sources: [[7, 1]] },
      { id: 3, text: "Fine.", sources: [[7, 2]] },
    ]);
    // Hello + there. is what was heard: no difference.
    expect(compareBodies(original, now, label).texts).toEqual([]);
  });

  it("sees two phrases that were joined as one place", () => {
    const now = body([
      { id: 1, text: "Hello there. How are you good?", sources: [[7, 0], [7, 1]] },
      { id: 3, text: "Fine.", sources: [[7, 2]] },
    ]);
    const out = compareBodies(original, now, label);
    expect(out.texts).toEqual([
      {
        anchor: 1,
        startMs: 1000,
        before: "Hello there. How are you?",
        after: "Hello there. How are you good?",
      },
    ]);
  });

  it("works the other way round, and the speakers follow the sources", () => {
    const heard = body(
      [
        { id: 1, text: "One.", sources: [[7, 0]], speakerId: 1 },
        { id: 2, text: "Two.", sources: [[7, 1]], speakerId: 2 },
      ],
      [
        { id: 1, name: null, ordinal: 1 },
        { id: 2, name: null, ordinal: 2 },
      ],
      true,
    );
    const now = body(
      [
        { id: 1, text: "One!", sources: [[7, 0]], speakerId: 1 },
        { id: 2, text: "Two.", sources: [[7, 1]], speakerId: 1 },
      ],
      [{ id: 1, name: "Anna", ordinal: 1 }],
    );
    const back = compareBodies(now, heard, label);
    expect(back.texts.map((t) => [t.before, t.after])).toEqual([["One!", "One."]]);
    expect(back.speakers.map((s) => [s.from, s.to])).toEqual([
      ["Anna", "Speaker 1"],
      ["Anna", "Speaker 2"],
    ]);
  });

  it("a phrase of the original that nothing holds any more is a removal", () => {
    const now = body([
      { id: 1, text: "Hello there.", sources: [[7, 0]] },
      { id: 3, text: "Fine.", sources: [[7, 2]] },
    ]);
    const out = compareBodies(original, now, label);
    expect(out.texts.map((t) => [t.before, t.after])).toEqual([["How are you?", ""]]);
  });
});

describe("3 hours, a tenth of the phrases changed", () => {
  const WORDS = "мы обсудили план запуск новой версии продукта и договорились о сроках на следующей неделе".split(" ");
  const COUNT = 3 * 3600 / 3; // a phrase of about three seconds
  const make = (changed: boolean, original: boolean): DocBody =>
    body(
      Array.from({ length: COUNT }, (_, i) => {
        const words = WORDS.map((w, k) => `${w}${(i + k) % 7 === 0 ? "ы" : ""}`);
        if (changed && i % 10 === 0) words[3 + (i % 5)] = "иначе";
        return {
          id: i + 1,
          text: words.join(" ") + ".",
          startMs: i * 3000,
          speakerId: i % 2 ? 1 : 2,
          sources: [[1, i]] as Array<[number, number]>,
        };
      }),
      [
        { id: 1, name: null, ordinal: 1 },
        { id: 2, name: changed ? "Олег" : null, ordinal: 2 },
      ],
      original,
    );

  /** Warm: the first run of a cold process is slow, as in findReplace.test.ts. */
  function time(run: () => number): { ms: number; changes: number } {
    for (let i = 0; i < 3; i += 1) run();
    const t = performance.now();
    const changes = run();
    return { ms: performance.now() - t, changes };
  }

  it("is compared and the words of every changed phrase are told in under a second", () => {
    const was = make(false, false);
    const is = make(true, false);
    const { ms, changes } = time(() => {
      const out = compareBodies(was, is, label);
      // The words of all of them, not only of the window that is drawn.
      for (const t of out.texts) wordDiff(t.before, t.after);
      return out.texts.length;
    });
    console.info(`versions: ${COUNT} phrases, ${changes} changed, by id: ${ms.toFixed(0)} ms`);
    expect(changes).toBe(COUNT / 10);
    expect(ms).toBeLessThan(1000);
  });

  it("the same through the sources of the original", () => {
    const was = make(false, true);
    const is = make(true, false);
    const { ms, changes } = time(() => {
      const out = compareBodies(was, is, label);
      for (const t of out.texts) wordDiff(t.before, t.after);
      return out.texts.length;
    });
    console.info(`versions: ${COUNT} phrases, ${changes} changed, by sources: ${ms.toFixed(0)} ms`);
    expect(changes).toBe(COUNT / 10);
    expect(ms).toBeLessThan(1000);
  });
});
