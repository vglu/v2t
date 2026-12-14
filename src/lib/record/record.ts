/** The stored record of a finished text (card 146), as `read_record` sends it. */

export type RecordSpeaker = { id: number; name: string | null; ordinal: number };

export type RecordPhrase = {
  id: number;
  kind: "speech" | "lost";
  startMs: number | null;
  endMs: number | null;
  /** For a lost span, the marker line. */
  text: string;
  speakerId: number | null;
  /** The span that was not recognised. */
  lost?: { fromMs: number; toMs: number; unrecoverable: boolean } | null;
};

export type RecordParagraph = {
  phraseIds: number[];
  speakerId: number | null;
  startMs: number | null;
  endMs: number | null;
};

/** The fields of Rust's `RecordDoc` the screen uses. */
export type RecordDoc = {
  id: string;
  title: string;
  /** "local", "cloud", "subtitles", or "imported" from the files of an earlier run. */
  madeBy: string;
  hasTimes: boolean;
  durationMs: number | null;
  speakers: RecordSpeaker[];
  phrases: RecordPhrase[];
  paragraphs: RecordParagraph[];
};

export type FoundRecord = {
  /** null: this text has no record, the screen shows the file. */
  doc: RecordDoc | null;
  /** The record store did not open. */
  unavailable?: boolean;
};

const call = async <T>(command: string, args: Record<string, unknown>) => {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(command, args);
};

/** The record of the text a queue row shows, if it has one. Never fails. */
export async function findRecord(itemId: string, path: string): Promise<FoundRecord> {
  try {
    // The file decides; the track only stands in when the path is not found.
    const recordId = await call<unknown>("open_record_for_item", { itemId, track: 1, path });
    if (typeof recordId !== "string") return { doc: null };
    const doc = await call<RecordDoc | null>("read_record", { recordId });
    return { doc: doc?.paragraphs?.length ? doc : null };
  } catch (e) {
    const message = e instanceof Error ? e.message : String(e);
    return { doc: null, unavailable: message.startsWith("records-unavailable") };
  }
}

/** The record as plain text, made by Rust. `speakerLabel` holds `{n}`,
 * `lostLabel` holds `{from}` and `{to}`: the window's words, filled in there. */
export function recordClipboardText(
  recordId: string,
  stamps: boolean,
  speakerLabel: string,
  lostLabel: string,
) {
  return call<string>("record_clipboard_text", { recordId, stamps, speakerLabel, lostLabel });
}
