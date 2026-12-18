/** Card 157: what a change of speaker reaches. */
import { describe, expect, it } from "vitest";
import type { RecordDoc } from "./record";
import {
  assign,
  canSplit,
  clipsOf,
  offerClips,
  offeredParagraphs,
  paragraphsOf,
  speakerForKey,
  speechOf,
  stillOffered,
} from "./speakerEdit";

/** One phrase per paragraph; `0` is a span that was not recognised. */
function talk(...who: number[]): RecordDoc {
  return {
    id: "r",
    title: "T",
    madeBy: "local",
    hasTimes: true,
    durationMs: 100_000,
    speakers: [1, 2, 3].map((n) => ({ id: n, name: null, ordinal: n })),
    phrases: who.map((w, i) => ({
      id: i + 1,
      kind: w === 0 ? "lost" : "speech",
      startMs: i * 1_000,
      endMs: i * 1_000 + 900,
      text: `p${i + 1}`,
      speakerId: w === 0 ? null : w,
    })),
    paragraphs: who.map((w, i) => ({
      phraseIds: [i + 1],
      speakerId: w === 0 ? null : w,
      startMs: i * 1_000,
      endMs: i * 1_000 + 900,
    })),
  };
}

describe("from here to the next change of speaker", () => {
  it("reaches exactly the paragraphs before the next change", () => {
    const doc = talk(1, 1, 2, 2, 2, 1, 1);
    expect(paragraphsOf(doc, 0, "run")).toEqual([0, 1]);
    expect(paragraphsOf(doc, 3, "run")).toEqual([3, 4]);
    expect(paragraphsOf(doc, 5, "run")).toEqual([5, 6]);
    expect(paragraphsOf(doc, 6, "run")).toEqual([6]);
  });

  it("is the one paragraph for 'only this paragraph'", () => {
    expect(paragraphsOf(talk(1, 1, 1), 0, "paragraph")).toEqual([0]);
  });

  it("goes on over a span that was not recognised, which is no change", () => {
    const doc = talk(1, 0, 1, 2);
    expect(paragraphsOf(doc, 0, "run")).toEqual([0, 2]);
    expect(speechOf(doc, paragraphsOf(doc, 0, "run"))).toEqual([1, 3]);
  });

  it("gives nothing for a paragraph that is not there", () => {
    expect(paragraphsOf(talk(1), 4, "run")).toEqual([]);
  });
});

describe("the phrases and the keys", () => {
  it("takes the recognised phrases of the paragraphs, in the order of the text", () => {
    expect(speechOf(talk(1, 0, 2), [2, 1, 0, 2])).toEqual([1, 3]);
  });

  it("makes an operation only when there is something to move", () => {
    expect(assign([], "new")).toBeNull();
    expect(assign([1, 2], { speakerId: 2 })).toEqual({
      kind: "assignSpeaker",
      phrases: [1, 2],
      to: { kind: "existing", speakerId: 2 },
    });
    expect(assign([3], "new")).toEqual({ kind: "assignSpeaker", phrases: [3], to: { kind: "new" } });
  });

  it("finds the speaker by the number on the screen, not by the id", () => {
    const doc = talk(1);
    doc.speakers = [
      { id: 7, name: null, ordinal: 1 },
      { id: 9, name: "Oleg", ordinal: 3 },
    ];
    expect(speakerForKey(doc, "1")).toBe(7);
    expect(speakerForKey(doc, "3")).toBe(9);
    expect(speakerForKey(doc, "2")).toBeUndefined();
    expect(speakerForKey(doc, "0")).toBeUndefined();
    expect(speakerForKey(doc, "a")).toBeUndefined();
    expect(speakerForKey(doc, "10")).toBeUndefined();
  });

  it("picks at most three clips, spread, and all of a speaker who has fewer", () => {
    const doc = talk(1, 2, 1, 1, 1, 1, 1, 2);
    expect(clipsOf(doc, 1).map((c) => c.id)).toEqual([1, 4, 7]);
    expect(clipsOf(doc, 2).map((c) => c.id)).toEqual([2, 8]);
    expect(clipsOf(doc, 3)).toEqual([]);
  });

  it("does not play a phrase without times or longer than a few seconds", () => {
    const doc = talk(1, 1);
    doc.phrases[0].startMs = null;
    doc.phrases[1].endMs = 60_000;
    expect(clipsOf(doc, 1)).toEqual([{ id: 2, startMs: 1_000, endMs: 9_000 }]);
  });
});

/** Card 158: what is offered when a speaker is split in two. */
describe("the offer of a split", () => {
  it("is possible only with the record's own sound and two phrases with times", () => {
    const doc = talk(1, 1, 2);
    expect(canSplit(doc, 1)).toBe(false);
    doc.hasAudioCopy = true;
    expect(canSplit(doc, 1)).toBe(true);
    expect(canSplit(doc, 2)).toBe(false);
    doc.phrases[1].startMs = null;
    expect(canSplit(doc, 1)).toBe(false);
  });

  it("keeps only what is still the speaker's and counts the paragraphs", () => {
    const doc = talk(1, 1, 2, 1, 1);
    expect(stillOffered(doc, 1, [2, 3, 4, 99])).toEqual([2, 4]);
    doc.paragraphs = [
      { phraseIds: [1, 2], speakerId: 1, startMs: 0, endMs: 1_900 },
      { phraseIds: [3], speakerId: 2, startMs: 2_000, endMs: 2_900 },
      { phraseIds: [4, 5], speakerId: 1, startMs: 3_000, endMs: 4_900 },
    ];
    expect(offeredParagraphs(doc, [2, 4, 5])).toBe(2);
    expect(offeredParagraphs(doc, [])).toBe(0);
  });

  it("plays up to five of the offered phrases, spread over all of them", () => {
    const doc = talk(1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2);
    expect(offerClips(doc, [2, 3, 4]).map((c) => c.id)).toEqual([2, 3, 4]);
    const ids = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10];
    expect(offerClips(doc, ids).map((c) => c.id)).toEqual([1, 3, 6, 8, 10]);
  });
});
