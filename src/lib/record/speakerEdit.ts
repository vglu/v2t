/**
 * Card 157: which paragraphs a change of speaker reaches, which phrases they hold, and the
 * clips that "Listen" plays. Pure: the operations themselves are Rust's.
 */
import type { SpeakerOp } from "./edits";
import type { RecordDoc } from "./record";

export type Scope = "paragraph" | "run";

const spoken = (doc: RecordDoc) => {
  const speech = new Set(doc.phrases.filter((p) => p.kind === "speech").map((p) => p.id));
  return (ids: readonly number[]) => ids.some((id) => speech.has(id));
};

/**
 * The paragraph at `index` and the ones after it up to the next change of speaker. A span that
 * was not recognised has no speaker, so a paragraph of it is neither part of the run nor its
 * end. Paragraphs are by index; a paragraph that is not there gives none.
 */
export function paragraphsOf(doc: RecordDoc, index: number, scope: Scope): number[] {
  const own = doc.paragraphs[index];
  if (!own) return [];
  if (scope === "paragraph") return [index];
  const hasSpeech = spoken(doc);
  const out = [index];
  for (let at = index + 1; at < doc.paragraphs.length; at += 1) {
    const next = doc.paragraphs[at];
    if (!hasSpeech(next.phraseIds)) continue;
    if (next.speakerId !== own.speakerId) break;
    out.push(at);
  }
  return out;
}

/** The recognised phrases of the paragraphs at `indexes`, in the order of the text. */
export function speechOf(doc: RecordDoc, indexes: readonly number[]): number[] {
  const speech = new Set(doc.phrases.filter((p) => p.kind === "speech").map((p) => p.id));
  return [...new Set(indexes)]
    .sort((a, b) => a - b)
    .flatMap((at) => doc.paragraphs[at]?.phraseIds ?? [])
    .filter((id) => speech.has(id));
}

export function assign(
  phrases: number[],
  to: { speakerId: number } | "new",
): SpeakerOp | null {
  if (!phrases.length) return null;
  return {
    kind: "assignSpeaker",
    phrases,
    to: to === "new" ? { kind: "new" } : { kind: "existing", speakerId: to.speakerId },
  };
}

/** The speaker that has number `key` ("1".."9") on the screen; `undefined` for any other key. */
export function speakerForKey(doc: RecordDoc, key: string): number | undefined {
  if (!/^[1-9]$/.test(key)) return undefined;
  return doc.speakers.find((s) => s.ordinal === Number(key))?.id;
}

/** How many phrases of a speaker "Listen" plays, and the longest it plays of one. */
export const CLIPS = 3;
const CLIP_MAX_MS = 8_000;

export type Clip = { id: number; startMs: number; endMs: number };

/**
 * Up to three phrases of the speaker, spread over the record, each not longer than a few
 * seconds. Phrases without times cannot be played. Few phrases: all of them.
 */
export function clipsOf(doc: RecordDoc, speakerId: number): Clip[] {
  const own = doc.phrases.flatMap((p) =>
    p.kind === "speech" && p.speakerId === speakerId && p.startMs !== null && p.endMs !== null
      ? [{ id: p.id, startMs: p.startMs, endMs: Math.min(p.endMs, p.startMs + CLIP_MAX_MS) }]
      : [],
  );
  if (own.length <= CLIPS) return own;
  // The middle ones of the first, the half and the last third: not all from one place.
  return [0, Math.floor((own.length - 1) / 2), own.length - 1].map((i) => own[i]);
}

// --- Card 158: "Try to split this speaker in two" ---

/** The speaker has two phrases with times, and the record has its own sound to tell them by. */
export function canSplit(doc: RecordDoc, speakerId: number): boolean {
  if (!doc.hasAudioCopy) return false;
  return (
    doc.phrases.filter(
      (p) => p.kind === "speech" && p.speakerId === speakerId && p.startMs !== null && p.endMs !== null,
    ).length >= 2
  );
}

/** What was offered, and still the speaker's: the text may have been changed while Rust listened. */
export function stillOffered(doc: RecordDoc, speakerId: number, offered: readonly number[]): number[] {
  const own = new Set(
    doc.phrases.filter((p) => p.kind === "speech" && p.speakerId === speakerId).map((p) => p.id),
  );
  return offered.filter((id) => own.has(id));
}

/** How many paragraphs hold a phrase that is offered. */
export function offeredParagraphs(doc: RecordDoc, phrases: readonly number[]): number {
  const offered = new Set(phrases);
  return doc.paragraphs.filter((p) => p.phraseIds.some((id) => offered.has(id))).length;
}

/** The most phrases that "Listen" of an offer plays, spread over all of them. */
export const OFFER_CLIPS = 5;

/** A few of the offered phrases, spread over the record, to hear before agreeing. */
export function offerClips(doc: RecordDoc, phrases: readonly number[]): Clip[] {
  const offered = new Set(phrases);
  const own = doc.phrases.flatMap((p) =>
    offered.has(p.id) && p.startMs !== null && p.endMs !== null
      ? [{ id: p.id, startMs: p.startMs, endMs: Math.min(p.endMs, p.startMs + CLIP_MAX_MS) }]
      : [],
  );
  if (own.length <= OFFER_CLIPS) return own;
  return Array.from({ length: OFFER_CLIPS }, (_, i) => own[Math.round((i * (own.length - 1)) / (OFFER_CLIPS - 1))]);
}
