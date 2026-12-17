/** Card 166: which paragraph a key frame stands at, and where a press on it goes. */
import { describe, expect, it } from "vitest";
import { frameSeconds, framesByParagraph } from "./frames";

const f = (ms: number) => ({ ms, path: `C:\\r\\frames\\${ms}.jpg` });
const para = (startMs: number | null, endMs: number | null) => ({ startMs, endMs });

describe("the paragraph of a frame", () => {
  const paragraphs = [para(0, 5_000), para(12_000, 20_000), para(40_000, 45_000)];

  it("is the one whose time holds the frame", () => {
    const by = framesByParagraph(paragraphs, [f(3_000), f(12_000), f(19_999), f(41_000)], 0);
    expect([...by.keys()]).toEqual([0, 1, 2]);
    expect(by.get(1)?.map((x) => x.ms)).toEqual([12_000, 19_999]);
  });

  it("is the nearest start for a frame between two paragraphs", () => {
    // 6 s is 6 s after the first start and 6 s before the second: a tie goes to the earlier.
    // 8 s is 8 s after the first start and 4 s before the second.
    // 30 s is 18 s after the second start and 10 s before the third.
    const by = framesByParagraph(paragraphs, [f(6_000), f(8_000), f(30_000)], 0);
    expect(by.get(0)?.map((x) => x.ms)).toEqual([6_000]);
    expect(by.get(1)?.map((x) => x.ms)).toEqual([8_000]);
    expect(by.get(2)?.map((x) => x.ms)).toEqual([30_000]);
  });

  it("is the first for a frame before the text and the last for one after it", () => {
    const later = [para(2_000, 5_000), para(10_000, 12_000)];
    const by = framesByParagraph(later, [f(500), f(300_000)], 0);
    expect(by.get(0)?.map((x) => x.ms)).toEqual([500]);
    expect(by.get(1)?.map((x) => x.ms)).toEqual([300_000]);
  });

  it("counts from the first sound of a file whose clock does not start at zero", () => {
    // The file's 22 s is 12 s of the recording: the second paragraph.
    const by = framesByParagraph(paragraphs, [f(22_000)], 10_000);
    expect([...by.keys()]).toEqual([1]);
  });

  it("skips paragraphs without times and gives nothing for a text without any", () => {
    const by = framesByParagraph([para(null, null), para(5_000, 9_000), para(null, null)], [f(1_000)], 0);
    expect([...by.keys()]).toEqual([1]);
    expect(framesByParagraph([para(null, null)], [f(1_000)], 0).size).toBe(0);
    expect(framesByParagraph([], [f(1_000)], 0).size).toBe(0);
  });

  it("keeps every frame once, in time order, whatever the order given", () => {
    const given = [f(41_000), f(3_000), f(13_000), f(12_500)];
    const by = framesByParagraph(paragraphs, given, 0);
    expect([...by.values()].flat().map((x) => x.ms)).toEqual([3_000, 12_500, 13_000, 41_000]);
  });
});

describe("where the player goes for a frame", () => {
  it("is the time of the frame on the recording's clock, never before the start", () => {
    expect(frameSeconds(f(13_500), 0)).toBe(13.5);
    expect(frameSeconds(f(13_500), 9_940)).toBeCloseTo(3.56, 3);
    expect(frameSeconds(f(2_000), 9_940)).toBe(0);
  });
});
