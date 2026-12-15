/** Card 154 (design §3.4): an edited paragraph goes back into its phrases. */
import { describe, expect, it } from "vitest";
import { mapEdit, paragraphText } from "./editMapping";

const phrases = (...texts: string[]) => texts.map((text, i) => ({ id: i + 1, text }));
const FOUR = phrases("Helo there.", "How are you?", "We start at noon.", "Bring the plan.");

/** The paragraph with `from` replaced by `to`, mapped back. */
const edit = (from: string, to: string, all = FOUR) =>
  mapEdit(all, paragraphText(all).replace(from, to));

describe("editMapping", () => {
  it("changes only the phrase of the one corrected word", () => {
    expect(edit("Helo", "Hello")).toEqual([{ phraseId: 1, text: "Hello there." }]);
    expect(edit("noon", "nine")).toEqual([{ phraseId: 3, text: "We start at nine." }]);
  });

  it("keeps a corrected first or last word in its own phrase", () => {
    expect(edit("How", "Now")).toEqual([{ phraseId: 2, text: "Now are you?" }]);
    expect(edit("there.", "their.")).toEqual([{ phraseId: 1, text: "Helo their." }]);
  });

  it("puts what is inserted at the start into the first phrase", () => {
    expect(edit("Helo", "So, Helo")).toEqual([{ phraseId: 1, text: "So, Helo there." }]);
  });

  it("puts what is inserted later into the phrase of the word before", () => {
    expect(edit("How", "And How")).toEqual([{ phraseId: 1, text: "Helo there. And" }]);
    expect(edit("plan.", "plan. Thanks!")).toEqual([
      { phraseId: 4, text: "Bring the plan. Thanks!" },
    ]);
  });

  it("keeps punctuation with the word it is typed against", () => {
    expect(edit("How", "«How")).toEqual([{ phraseId: 2, text: "«How are you?" }]);
    expect(edit("you?", "you?!")).toEqual([{ phraseId: 2, text: "How are you?!" }]);
  });

  it("handles Cyrillic and words with a hyphen", () => {
    const all = phrases("Мы говорили по-русски.", "Кто-то опаздывает.", "Ждём пол-часа.");
    expect(edit("Кто-то", "Кто-нибудь", all)).toEqual([
      { phraseId: 2, text: "Кто-нибудь опаздывает." },
    ]);
    expect(edit("по-русски", "по-украински", all)).toEqual([
      { phraseId: 1, text: "Мы говорили по-украински." },
    ]);
    expect(edit("пол-часа", "полчаса", all)).toEqual([{ phraseId: 3, text: "Ждём полчаса." }]);
  });

  it("corrects two neighbouring words of two phrases, each in its own", () => {
    expect(edit("there. How", "their. Who")).toEqual([
      { phraseId: 1, text: "Helo their." },
      { phraseId: 2, text: "Who are you?" },
    ]);
  });

  it("leaves a phrase whose words were all deleted empty", () => {
    expect(edit("How are you? ", "")).toEqual([{ phraseId: 2, text: "" }]);
  });

  it("keeps the line breaks of a text without times", () => {
    const all = phrases("First line.\nSecond line.");
    expect(mapEdit(all, "First line.\nSecond lines.")).toEqual([
      { phraseId: 1, text: "First line.\nSecond lines." },
    ]);
  });

  it("changes nothing for the same text, spacing apart, or a blank one", () => {
    expect(mapEdit(FOUR, paragraphText(FOUR))).toEqual([]);
    expect(mapEdit(FOUR, `  ${paragraphText(FOUR).replace("? ", "?   ")}  `)).toEqual([]);
    expect(mapEdit(FOUR, "   \n ")).toEqual([]);
  });

  it("answers with what differs from the texts stored now, not from the typed-over ones", () => {
    // Saved once with the first word deleted, then a new one typed.
    const stored = phrases("Helo there.", "are you?", "We start at noon.", "Bring the plan.");
    const typed = paragraphText(FOUR).replace("How", "Now");
    expect(mapEdit(FOUR, typed, stored)).toEqual([{ phraseId: 2, text: "Now are you?" }]);
  });
});
