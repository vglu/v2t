/**
 * Card 159 (design §3.5): the versions of a record and the comparison "was / is".
 * The store keeps the texts; this file joins two of them phrase by phrase and
 * tells the words that differ, only in the phrases that differ.
 */
import { diffArrays } from "diff";

export type VersionRef = { kind: "original" } | { kind: "saved"; id: number } | { kind: "now" };

/** One line of the list of versions, as `record_versions` sends it. */
export type VersionInfo = {
  version: VersionRef;
  /** Why a snapshot was taken; `null` for "Original" and "Now". */
  reason: string | null;
  label: string | null;
  revision: number | null;
  createdAt: string | null;
};

export type BodyPhrase = {
  id: number;
  kind: string;
  startMs: number | null;
  endMs: number | null;
  text: string;
  speakerId: number | null;
  /** `[recognition, seq]` of what the phrase was made of. */
  sources: Array<[number, number]>;
};

export type BodySpeaker = { id: number; name: string | null; ordinal: number };

/** One text of a record, as `record_version_body` sends it. */
export type DocBody = {
  /** The text the recognition made: its phrases are joined by `sources`. */
  original: boolean;
  phrases: BodyPhrase[];
  speakers: BodySpeaker[];
};

export const sameVersion = (a: VersionRef, b: VersionRef) =>
  a.kind === b.kind && (a.kind !== "saved" || (b as { id: number }).id === a.id);

export const versionKey = (v: VersionRef) => (v.kind === "saved" ? `saved:${v.id}` : v.kind);

// --- Words. ---

export type DiffPart = { kind: "same" | "removed" | "added"; text: string };

const segmenter = new Intl.Segmenter(undefined, { granularity: "word" });

const pieces = (text: string) => [...segmenter.segment(text)].map(({ segment }) => segment);

/**
 * What differs between two texts, by words and signs (`Intl.Segmenter`, not
 * letters): "пришёл → ушёл" is one word out and one in. The space is a piece too,
 * so the parts read on as the texts do.
 */
export function wordDiff(before: string, after: string): DiffPart[] {
  const out: DiffPart[] = [];
  for (const change of diffArrays(pieces(before), pieces(after))) {
    const kind = change.added ? "added" : change.removed ? "removed" : "same";
    const text = change.value.join("");
    const last = out[out.length - 1];
    if (last?.kind === kind) last.text += text;
    else out.push({ kind, text });
  }
  return out;
}

// --- Phrases. ---

export type TextChange = {
  /** A phrase of the later text (or of the earlier, where nothing took its place). */
  anchor: number | null;
  startMs: number | null;
  before: string;
  after: string;
};

export type SpeakerChange = {
  anchor: number | null;
  startMs: number | null;
  from: string | null;
  to: string | null;
};

export type Comparison = {
  texts: TextChange[];
  speakers: SpeakerChange[];
  /** How many phrases went from one speaker to another, the most first. */
  speakerTally: Array<{ from: string | null; to: string | null; count: number }>;
  /** Where the first difference is, in time; to go there and play from it. */
  first: { anchor: number | null; startMs: number | null } | null;
};

/** Spaces that differ are no difference. */
const plain = (text: string) => text.replace(/\s+/g, " ").trim();

const key = ([recognition, seq]: [number, number]) => `${recognition}:${seq}`;

type Unit = {
  anchor: number | null;
  startMs: number | null;
  /** What the earlier text says, and the later one. */
  before: string;
  after: string;
};

const speechOf = (body: DocBody) => body.phrases.filter((p) => p.kind === "speech");

function speakerLabels(body: DocBody, unnamed: (ordinal: number) => string) {
  const by = new Map(body.speakers.map((s) => [s.id, s.name?.trim() || unnamed(s.ordinal)]));
  return (phrase: BodyPhrase) => (phrase.speakerId === null ? null : (by.get(phrase.speakerId) ?? null));
}

/** The same phrases in both texts are the same numbers. */
function pairById(was: DocBody, is: DocBody) {
  const earlier = speechOf(was);
  const later = speechOf(is);
  const inLater = new Set(later.map((p) => p.id));
  const byId = new Map(earlier.map((p) => [p.id, p]));
  // What the later text dropped is told after the phrase that came before it.
  const dropped = new Map<number | null, BodyPhrase[]>();
  let last: number | null = null;
  for (const phrase of earlier) {
    if (inLater.has(phrase.id)) last = phrase.id;
    else dropped.set(last, [...(dropped.get(last) ?? []), phrase]);
  }
  const units: Unit[] = [];
  const speakers: Array<{ before: BodyPhrase | undefined; after: BodyPhrase }> = [];
  const drop = (after: number | null) => {
    for (const phrase of dropped.get(after) ?? []) {
      units.push({ anchor: after, startMs: phrase.startMs, before: phrase.text, after: "" });
    }
  };
  drop(null);
  for (const phrase of later) {
    const old = byId.get(phrase.id);
    units.push({
      anchor: phrase.id,
      startMs: phrase.startMs,
      before: old?.text ?? "",
      after: phrase.text,
    });
    if (old) speakers.push({ before: old, after: phrase });
    drop(phrase.id);
  }
  return { units, speakers };
}

/**
 * The original is not numbered like a document: a phrase of a later text was made
 * of one or more of its spans (a split shares one, a join holds several). Phrases
 * and spans that share a span are one place.
 */
function pairBySources(heard: DocBody, other: DocBody, heardIsEarlier: boolean) {
  const spans = speechOf(heard);
  const phrases = speechOf(other);
  const parent = new Map<string, string>();
  const find = (node: string): string => {
    let root = node;
    while ((parent.get(root) ?? root) !== root) root = parent.get(root)!;
    parent.set(node, root);
    return root;
  };
  const join = (a: string, b: string) => parent.set(find(a), find(b));
  for (const span of spans) for (const s of span.sources.slice(0, 1)) find(`s:${key(s)}`);
  phrases.forEach((phrase, i) => {
    find(`p:${i}`);
    for (const s of phrase.sources) join(`p:${i}`, `s:${key(s)}`);
  });

  const places = new Map<string, { spans: BodyPhrase[]; phrases: BodyPhrase[] }>();
  const place = (root: string) => {
    let found = places.get(root);
    if (!found) places.set(root, (found = { spans: [], phrases: [] }));
    return found;
  };
  for (const span of spans) {
    if (span.sources[0]) place(find(`s:${key(span.sources[0])}`)).spans.push(span);
  }
  phrases.forEach((phrase, i) => place(find(`p:${i}`)).phrases.push(phrase));

  const units: Unit[] = [];
  const done = new Set<string>();
  const emit = (root: string) => {
    if (done.has(root)) return;
    done.add(root);
    const { spans, phrases } = places.get(root)!;
    const heardText = spans.map((p) => p.text).join(" ");
    const otherText = phrases.map((p) => p.text).join(" ");
    units.push({
      anchor: phrases[0]?.id ?? null,
      startMs: phrases[0]?.startMs ?? spans[0]?.startMs ?? null,
      before: heardIsEarlier ? heardText : otherText,
      after: heardIsEarlier ? otherText : heardText,
    });
  };
  // In the order of what was heard; what has no span of it comes last.
  for (const span of spans) {
    if (span.sources[0]) emit(find(`s:${key(span.sources[0])}`));
  }
  phrases.forEach((_, i) => emit(find(`p:${i}`)));

  const byKey = new Map(spans.flatMap((p) => (p.sources[0] ? [[key(p.sources[0]), p] as const] : [])));
  const speakers = phrases.flatMap((phrase) => {
    const span = phrase.sources[0] ? byKey.get(key(phrase.sources[0])) : undefined;
    if (!span) return [];
    return [heardIsEarlier ? { before: span, after: phrase } : { before: phrase, after: span }];
  });
  return { units, speakers };
}

/**
 * Two texts of a record, `was` and `is`. Only the phrases that differ are listed;
 * the words that differ in them are `wordDiff` of each, asked for the ones drawn.
 * `unnamed(n)` is how a speaker without a name reads ("Speaker 2").
 */
export function compareBodies(
  was: DocBody,
  is: DocBody,
  unnamed: (ordinal: number) => string,
): Comparison {
  const paired =
    was.original && !is.original
      ? pairBySources(was, is, true)
      : is.original && !was.original
        ? pairBySources(is, was, false)
        : pairById(was, is);

  const texts: TextChange[] = paired.units.filter((u) => plain(u.before) !== plain(u.after));

  const nameOf = { was: speakerLabels(was, unnamed), is: speakerLabels(is, unnamed) };
  const speakers: SpeakerChange[] = [];
  const tally = new Map<string, { from: string | null; to: string | null; count: number }>();
  for (const { before, after } of paired.speakers) {
    const from = before ? nameOf.was(before) : null;
    const to = nameOf.is(after);
    if (from === to) continue;
    speakers.push({ anchor: after.id, startMs: after.startMs, from, to });
    const slot = `${from}\u0000${to}`;
    const seen = tally.get(slot);
    if (seen) seen.count += 1;
    else tally.set(slot, { from, to, count: 1 });
  }

  const all = [...texts, ...speakers];
  let first: Comparison["first"] = null;
  for (const change of all) {
    const at = change.startMs ?? Infinity;
    if (!first || at < (first.startMs ?? Infinity)) {
      first = { anchor: change.anchor, startMs: change.startMs };
    }
  }
  return {
    texts,
    speakers,
    speakerTally: [...tally.values()].sort((a, b) => b.count - a.count),
    first,
  };
}

// --- The store. ---

const call = async <T>(command: string, args: Record<string, unknown>) => {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(command, args);
};

export const versionPorts = {
  list: (recordId: string) => call<VersionInfo[]>("record_versions", { recordId }),
  body: (recordId: string, version: VersionRef) =>
    call<DocBody>("record_version_body", { recordId, version }),
  save: (recordId: string, reason: "manual" | "session-start", label?: string) =>
    call<number | null>("save_record_version", { recordId, reason, label: label ?? null }),
};

const started = new Set<string>();

/**
 * The first time in this session that a record is about to be changed, its text
 * is kept as a version. Once per record; a failure is not the person's concern.
 */
export function startSession(recordId: string): Promise<unknown> {
  if (started.has(recordId)) return Promise.resolve();
  started.add(recordId);
  return versionPorts.save(recordId, "session-start").catch(() => {});
}
