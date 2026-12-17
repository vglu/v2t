/**
 * Card 155: find and replace in the data of a record (not the browser's search).
 *
 * THE RULE, one for the preview here and for `ReplaceAll` in Rust
 * (`src-tauri/src/record_find.rs`). Both are run over the same cases in
 * `findReplaceCases.json`; change the rule in both places or the tests fail.
 *
 * - The search text is literal, never a pattern. The replacement is literal.
 * - Case: with `caseSensitive` off, letters match by simple Unicode case folding.
 * - Matches do not overlap; they are taken from left to right.
 * - `wholeWord` (never `\b`, which knows only Latin letters): a word character is
 *   a letter, a digit, a mark or "_". A match must not touch a word character
 *   on a side where the search text itself ends in a word character. A hyphen
 *   between two word characters belongs to the word: "кот" is not found in
 *   "кот-баюн", and "кот-баюн" is found whole.
 * - A match that fails the check is skipped by one character, so a later,
 *   overlapping match is still found.
 * - An empty search finds nothing.
 */
import type { RecordPhrase } from "./record";

export type FindSpec = { find: string; caseSensitive: boolean; wholeWord: boolean };
/** Places in the text of a phrase, in UTF-16 units. */
export type TextMatch = { from: number; to: number };

const WORD = /^[\p{L}\p{N}\p{M}_]$/u;
const HYPHENS = "-\u2010\u2011";

const isWord = (char: string | undefined) => char !== undefined && WORD.test(char);
const isHyphen = (char: string | undefined) => char !== undefined && HYPHENS.includes(char);

/** The character that ends at `end` (a code point, not a code unit). */
function before(text: string, end: number): string | undefined {
  if (end <= 0) return undefined;
  const low = text.charCodeAt(end - 1);
  if (end >= 2 && low >= 0xdc00 && low <= 0xdfff) {
    const high = text.charCodeAt(end - 2);
    if (high >= 0xd800 && high <= 0xdbff) return text.slice(end - 2, end);
  }
  return text[end - 1];
}

/** The character that starts at `start`. */
function after(text: string, start: number): string | undefined {
  if (start >= text.length) return undefined;
  const point = text.codePointAt(start);
  return point === undefined ? undefined : String.fromCodePoint(point);
}

const escape = (find: string) => find.replace(/[\\^$.*+?()[\]{}|]/g, "\\$&");

type Matcher = (text: string) => TextMatch[];

/** A matcher for one search, to run over many phrases. */
export function matcherOf({ find, caseSensitive, wholeWord }: FindSpec): Matcher {
  if (!find) return () => [];
  const re = new RegExp(escape(find), caseSensitive ? "gu" : "giu");
  const leading = isWord(after(find, 0));
  const trailing = isWord(before(find, find.length));
  const fits = (text: string, from: number, to: number) => {
    if (!wholeWord) return true;
    if (leading) {
      const near = before(text, from);
      if (isWord(near)) return false;
      if (isHyphen(near) && isWord(before(text, from - near!.length))) return false;
    }
    if (trailing) {
      const near = after(text, to);
      if (isWord(near)) return false;
      if (isHyphen(near) && isWord(after(text, to + near!.length))) return false;
    }
    return true;
  };
  return (text) => {
    const out: TextMatch[] = [];
    re.lastIndex = 0;
    for (let found = re.exec(text); found; found = re.exec(text)) {
      const from = found.index;
      const to = from + found[0].length;
      if (fits(text, from, to)) {
        out.push({ from, to });
        re.lastIndex = to;
      } else {
        re.lastIndex = from + (after(text, from)?.length ?? 1);
      }
    }
    return out;
  };
}

export const findInText = (text: string, spec: FindSpec): TextMatch[] => matcherOf(spec)(text);

/** `text` with the place `match` given `replacement`. */
export const replaceMatch = (text: string, match: TextMatch, replacement: string) =>
  text.slice(0, match.from) + replacement + text.slice(match.to);

/** All the matches of `text` replaced; what Rust's `ReplaceAll` makes of one phrase. */
export function replaceInText(text: string, spec: FindSpec, replacement: string) {
  const found = findInText(text, spec);
  let out = "";
  let at = 0;
  for (const { from, to } of found) {
    out += text.slice(at, from) + replacement;
    at = to;
  }
  return { text: out + text.slice(at), count: found.length };
}

export type Hit = {
  phraseId: number;
  startMs: number | null;
  text: string;
  matches: TextMatch[];
};

export type Preview = { hits: Hit[]; total: number };

/** What would be replaced, before it is: the phrases with a match and their number. */
export function previewOf(phrases: readonly RecordPhrase[], spec: FindSpec): Preview {
  const match = matcherOf(spec);
  const hits: Hit[] = [];
  let total = 0;
  for (const phrase of phrases) {
    // A span that was not recognised is data, not text.
    if (phrase.kind !== "speech") continue;
    const matches = match(phrase.text);
    if (!matches.length) continue;
    total += matches.length;
    hits.push({ phraseId: phrase.id, startMs: phrase.startMs, text: phrase.text, matches });
  }
  return { hits, total };
}
