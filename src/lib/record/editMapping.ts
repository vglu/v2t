/**
 * Card 154 (design §3.4): the window edits a paragraph, the store keeps phrases.
 * The words of the paragraph before and after are compared: a word that stayed
 * stays in its phrase, a corrected one takes the phrase of the word it replaces,
 * an inserted one the phrase of the word before it (at the start, after it).
 */
import { diffArrays } from "diff";

export type PhraseText = { phraseId: number; text: string };
type Phrase = { id: number; text: string };

type Token = { value: string; from: number; to: number; word: boolean };

const segmenter = new Intl.Segmenter(undefined, { granularity: "word" });

/** The words and the signs of a text, without the space between them. */
function tokens(text: string): Token[] {
  return [...segmenter.segment(text)]
    .filter(({ segment }) => segment.trim() !== "")
    .map(({ segment, index, isWordLike }) => ({
      value: segment,
      from: index,
      to: index + segment.length,
      word: Boolean(isWordLike),
    }));
}

/** What the field of a paragraph holds. */
export const paragraphText = (phrases: readonly Phrase[]) =>
  phrases
    .map((phrase) => phrase.text)
    .filter(Boolean)
    .join(" ");

/** For each word of the new text, the phrase it belongs to. */
function owners(before: Array<Token & { phrase: number }>, after: Token[]): number[] {
  const out: Array<number | undefined> = after.map(() => undefined);
  let old = 0;
  let next = 0;
  let removed: Array<Token & { phrase: number }> = [];
  // A replaced word hands its phrase on; so does a sign to a sign.
  const taken = { word: 0, sign: 0 };
  for (const change of diffArrays(
    before.map((token) => token.value),
    after.map((token) => token.value),
  )) {
    const count = change.value.length;
    if (change.removed) {
      removed = removed.concat(before.slice(old, old + count));
      old += count;
    } else if (change.added) {
      for (let i = next; i < next + count; i += 1) {
        const kind = after[i].word ? "word" : "sign";
        const same = removed.filter((token) => token.word === after[i].word);
        if (same.length) out[i] = same[Math.min(taken[kind]++, same.length - 1)].phrase;
      }
      next += count;
    } else {
      for (let i = 0; i < count; i += 1) out[next++] = before[old++].phrase;
      removed = [];
      taken.word = 0;
      taken.sign = 0;
    }
  }
  // What was only inserted: with what it is typed against, else with the word
  // before, else with the first one after.
  let last: number | undefined;
  for (let from = 0; from < after.length; ) {
    let to = from + 1;
    while (to < after.length && after[to].from === after[to - 1].to) to += 1;
    let near = out.slice(from, to).find((phrase) => phrase !== undefined);
    near ??= last ?? out.slice(to).find((phrase) => phrase !== undefined) ?? 0;
    for (let i = from; i < to; i += 1) {
      // Phrases follow each other: none takes a word from before the last one.
      last = Math.max(out[i] ?? near, last ?? 0);
      near = last;
      out[i] = last;
    }
    from = to;
  }
  return out as number[];
}

/**
 * The phrases whose text `typed` changes. `phrases` are the ones of the
 * paragraph as they were when its editing began, `stored` the same ones as the
 * store holds them now. A blank paragraph changes nothing.
 */
export function mapEdit(
  phrases: readonly Phrase[],
  typed: string,
  stored: readonly Phrase[] = phrases,
): PhraseText[] {
  const after = tokens(typed);
  if (!after.length || !phrases.length) return [];
  const before = phrases.flatMap(({ text }, phrase) =>
    tokens(text).map((token) => ({ ...token, phrase })),
  );
  const of = owners(before, after);
  const now = new Map(stored.map((phrase) => [phrase.id, phrase.text]));
  return phrases.flatMap(({ id }, phrase) => {
    const first = of.indexOf(phrase);
    const text = first < 0 ? "" : typed.slice(after[first].from, after[of.lastIndexOf(phrase)].to);
    return now.get(id)?.trim() === text ? [] : [{ phraseId: id, text }];
  });
}
