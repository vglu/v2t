/** Pure layout of a record for its screen: paragraphs, search and who spoke when. */
import { PARAGRAPH } from "../transcriptText";
import type { RecordDoc, RecordParagraph, RecordPhrase } from "./record";

export type Span = { phrase: RecordPhrase; from: number };
export type Block = {
  /** The id of the first phrase. */
  id: number;
  paragraph: RecordParagraph;
  /** The text the search reads: phrases joined, a lost span on its own line. */
  text: string;
  spans: Span[];
};

export function blocks(doc: RecordDoc): Block[] {
  const phrases = new Map(doc.phrases.map((phrase) => [phrase.id, phrase]));
  return doc.paragraphs.map((paragraph) => {
    let text = "";
    let last: RecordPhrase | undefined;
    const spans: Span[] = [];
    for (const id of paragraph.phraseIds) {
      const phrase = phrases.get(id);
      if (!phrase) continue;
      if (last) text += phrase.kind === "speech" && last.kind === "speech" ? " " : "\n";
      spans.push({ phrase, from: text.length });
      text += phrase.text;
      last = phrase;
    }
    return { id: paragraph.phraseIds[0], paragraph, text, spans };
  });
}

/** Where a text without times breaks into paragraphs on screen, as places of
 * `text`: at its lines, and a very long line at a sentence end. */
export function readingRanges(text: string): Array<[number, number]> {
  const out: Array<[number, number]> = [];
  for (const line of text.matchAll(/[^\r\n]+/g)) {
    let from = line.index;
    for (const end of line[0].matchAll(/[.!?…。]\s+/g)) {
      const after = line.index + end.index + 1;
      if (after - from < PARAGRAPH) continue;
      out.push([from, after]);
      from = line.index + end.index + end[0].length;
    }
    const rest = line.index + line[0].length;
    if (text.slice(from, rest).trim()) out.push([from, rest]);
  }
  return out;
}

export type Match = { block: number; from: number; to: number };

/** Every place of `query` in the text, whatever the case. */
export function findMatches(all: Block[], query: string): Match[] {
  if (!query.trim()) return [];
  const pattern = new RegExp(query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "giu");
  return all.flatMap((block, index) =>
    [...block.text.matchAll(pattern)].map((found) => ({
      block: index,
      from: found.index,
      to: found.index + found[0].length,
    })),
  );
}

/** The paragraph said at `time` ("MM:SS" or "HH:MM:SS"); -1 without times. */
export function blockAtTime(all: Block[], time: string): number {
  const wanted = time.split(":").reduce((sum, part) => sum * 60 + Number(part), 0);
  let found = -1;
  for (let i = 0; i < all.length; i += 1) {
    const start = all[i].paragraph.startMs;
    if (start === null) continue;
    // Marks are whole seconds; before the first phrase it is the first paragraph.
    if (found >= 0 && Math.floor(start / 1000) > wanted) break;
    found = i;
  }
  return found;
}

export type Lane = {
  speaker: number;
  /** Share of all the time speakers talk, in percent. */
  share: number;
  /** Places on the whole length, in percent. */
  parts: Array<{ left: number; width: number }>;
};

/** Who spoke when: one lane per speaker, neighbouring phrases drawn as one part. */
export function lanes(doc: RecordDoc): Lane[] {
  const length = Math.max(
    doc.durationMs ?? 0,
    ...doc.phrases.map((phrase) => phrase.endMs ?? 0),
    1,
  );
  const spans = new Map<number, Array<[number, number]>>(doc.speakers.map((s) => [s.id, []]));
  let previous: number | null = null;
  for (const { speakerId, startMs, endMs } of doc.phrases) {
    const own = speakerId === null ? undefined : spans.get(speakerId);
    if (!own || startMs === null || endMs === null) {
      previous = null;
      continue;
    }
    const last = own[own.length - 1];
    if (previous === speakerId && last) last[1] = Math.max(last[1], endMs);
    else own.push([startMs, endMs]);
    previous = speakerId;
  }
  const talked = (own: Array<[number, number]>) => own.reduce((sum, [a, b]) => sum + b - a, 0);
  const total = Math.max([...spans.values()].reduce((sum, own) => sum + talked(own), 0), 1);
  return doc.speakers.map(({ id }) => {
    const own = spans.get(id) ?? [];
    return {
      speaker: id,
      share: Math.round((talked(own) / total) * 100),
      parts: own.map(([a, b]) => ({ left: (a / length) * 100, width: ((b - a) / length) * 100 })),
    };
  });
}

/** `00:12:03`. */
export function clock(ms: number): string {
  const seconds = Math.floor(ms / 1000);
  return [Math.floor(seconds / 3600), Math.floor(seconds / 60) % 60, seconds % 60]
    .map((part) => String(part).padStart(2, "0"))
    .join(":");
}
