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
  /** +1 with every change of the text, undo and redo included. */
  revision?: number;
  canUndo?: boolean;
  canRedo?: boolean;
  /** Size of the saved audio copy; `null` when the record keeps none. */
  audioBytes?: number | null;
  /** The record keeps its own copy of the sound: speakers can be told apart. */
  hasAudioCopy?: boolean;
  /** "link" for a record made from a link, "local" for one made from a file. */
  sourceKind?: string;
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

/** Set by the editing of records (card 154), which loads with the text: a
 * record is read only after what was typed into it is stored. */
export const editing = {
  settle: (): Promise<unknown> => Promise.resolve(),
  /** `null`: all typed into the record is stored. Else stores it now; `false`
   * when it could not be. */
  store: (_recordId: string): Promise<boolean> | null => null,
};

/** A close that was held because typed text could not be saved. */
export type HeldClose = {
  edits: { title: string; text: string }[];
  retry(): void;
  keep(): void;
};

let held: HeldClose | null = null;
const heldListeners = new Set<() => void>();
export const heldClose = {
  get: () => held,
  set(next: HeldClose | null) {
    held = next;
    for (const listener of [...heldListeners]) listener();
  },
  subscribe(listener: () => void) {
    heldListeners.add(listener);
    return () => {
      heldListeners.delete(listener);
    };
  },
};

/** The record of the text a queue row shows, if it has one. Never fails. */
export async function findRecord(itemId: string, path: string): Promise<FoundRecord> {
  try {
    await editing.settle();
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

export type ExportFormat = "txt" | "srt" | "vtt" | "json";

/** Saves the record's current text; Rust opens the "save as" window. `null`: it
 * was closed. TXT follows `stamps` as "Copy text" does. */
export function exportRecord(
  recordId: string,
  format: ExportFormat,
  stamps: boolean,
  speakerLabel: string,
  lostLabel: string,
) {
  return call<string | null>("export_record", {
    recordId,
    format,
    stamps,
    speakerLabel,
    lostLabel,
  });
}

/** What "Update the text file in the folder" did. `changed`: the file was changed outside the
 * program and is untouched; `path` is the new name offered for the current text. */
export type TextFileUpdate = { status: "written" | "changed"; path: string };

/** Writes the record's current text into its text file in the folder, unless that file was
 * changed outside the program; `saveAsNew` saves under the name that was offered. */
export function updateRecordTextFile(
  recordId: string,
  stamps: boolean,
  speakerLabel: string,
  lostLabel: string,
  saveAsNew: boolean,
) {
  return call<TextFileUpdate>("update_record_text_file", {
    recordId,
    stamps,
    speakerLabel,
    lostLabel,
    saveAsNew,
  });
}

/** Removes the sound a record keeps; its text and times stay. */
export function deleteRecordAudio(recordId: string) {
  return call<void>("delete_record_audio", { recordId });
}

/** Removes the record: its edits, its saved audio and its folder. The files of the
 * result folder are not touched; the row of the queue stays. */
export function deleteRecord(recordId: string) {
  return call<void>("delete_record", { recordId });
}

/** The record as the store holds it now. */
export function readRecord(recordId: string) {
  return call<RecordDoc>("read_record", { recordId });
}

/** Downloads the sound of a record made from a link again. Rejects with the reason. */
export function saveRecordAudioAgain(recordId: string) {
  return call<void>("save_record_audio_again", { recordId });
}

/** What the saved records take on disk (card 165). */
export type RecordsSizes = { bytes: number; records: number; withAudio: number };

export function recordsSizes() {
  return call<RecordsSizes>("records_sizes", {});
}

/** Removes the saved audio of every record; the texts stay. How many records lost it. */
export function deleteAllRecordAudio() {
  return call<number>("delete_all_record_audio", {});
}

/** How many records have no row in the queue. */
export function countUnlistedRecords() {
  return call<number>("count_unlisted_records", {});
}

/** Removes the records that have no row in the queue. How many went. */
export function deleteUnlistedRecords() {
  return call<number>("delete_unlisted_records", {});
}

/** "1.2 GB" / "52 MB" / "40 kB": the size of what is kept, in the words of the language. */
export function storedSize(bytes: number, language: string) {
  const giga = 1024 * 1024 * 1024;
  if (bytes < giga) return fileSize(bytes, language);
  return new Intl.NumberFormat(language, {
    style: "unit",
    unit: "gigabyte",
    maximumFractionDigits: 1,
  }).format(bytes / giga);
}

/** "52 MB" in the words of the language, counted as the file manager counts. */
export function fileSize(bytes: number, language: string) {
  const big = bytes >= 1024 * 1024;
  const value = bytes / (big ? 1024 * 1024 : 1024);
  return new Intl.NumberFormat(language, {
    style: "unit",
    unit: big ? "megabyte" : "kilobyte",
    maximumFractionDigits: big && value < 10 ? 1 : 0,
  }).format(value);
}

/** The file the player may open, as Rust allowed it. */
export type RecordMedia = {
  path: string;
  kind: "audio" | "video";
  from: "original" | "keptVideo" | "copy" | "playback";
  /** A playback copy should be made before this is played. */
  wantsCopy?: boolean;
  /** The original was moved or changed. */
  originalMissing?: boolean;
  /** Where the sound starts on the file's clock (card 153). */
  soundStartMs?: number;
};

/** `soundOnly`: the window could not play the picture. Rejects when the record
 * has nothing to play. */
export function openRecordMedia(recordId: string, soundOnly: boolean) {
  return call<RecordMedia | null>("open_record_media", { recordId, soundOnly });
}

/** Makes what the window can play of a record's media (card 152). `soundOnly`:
 * the picture of an earlier copy did not play. */
export function makePlaybackCopy(recordId: string, soundOnly: boolean) {
  return call<{ soundOnly: boolean; savedBytes: number | null } | null>("make_playback_copy", {
    recordId,
    soundOnly,
  });
}

/** "Locate file…": Rust asks for the moved original. `false`: nothing was picked. */
export function locateRecordMedia(recordId: string) {
  return call<boolean | null>("locate_record_media", { recordId });
}

/** The record was left: its playback copy is called off. */
export function cancelPlaybackCopy(recordId: string) {
  return call<void>("cancel_playback_copy", { recordId });
}
