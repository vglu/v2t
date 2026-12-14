/** The text of a finished record: reading it and laying it out (card 98). */
import type { QueueItem } from "../types/queue";

export type TextProblem =
  | "missing"
  | "too_large"
  | "not_text"
  | "outside"
  | "path_too_long"
  | "failed";

/** Rust answers a refusal with a code in front of the English text. */
const CODES: Array<[string, TextProblem]> = [
  ["transcript-missing:", "missing"],
  ["transcript-too-large:", "too_large"],
  ["transcript-not-utf8:", "not_text"],
  ["transcript-outside:", "outside"],
  ["transcript-path-too-long:", "path_too_long"],
];

export async function readRecordText(
  itemId: string,
  path: string,
): Promise<{ text: string } | { problem: TextProblem }> {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    const text = await invoke<unknown>("read_record_text", { itemId, path });
    return typeof text === "string" ? { text } : { problem: "failed" };
  } catch (e) {
    const message = e instanceof Error ? e.message : String(e);
    return { problem: CODES.find(([code]) => message.startsWith(code))?.[1] ?? "failed" };
  }
}

/** About a screenful of reading. */
export const PARAGRAPH = 600;
/** `Name: …` or `[SPEAKER_00] …` starts a paragraph of its own. */
const SPEAKER = /^(\[|[^\s:.!?][^:.!?]{0,30}:\s)/;

/** Display only; copying takes the text as it is. Blank lines of the file are
 * kept as breaks; its short lines are joined, and a long run is cut at the end
 * of a line or of a sentence. */
export function paragraphs(text: string): string[] {
  const out: string[] = [];
  for (const block of text.split(/\r?\n\s*\r?\n/)) {
    let current = "";
    const close = () => {
      if (current) out.push(current);
      current = "";
    };
    for (const line of block.split(/\r?\n/)) {
      const pieces =
        line.length > PARAGRAPH ? line.split(/(?<=[.!?…。])\s+/) : [line];
      if (SPEAKER.test(line.trim())) close();
      for (const piece of pieces) {
        const words = piece.trim();
        if (!words) continue;
        if (current && current.length + words.length >= PARAGRAPH) close();
        current = current ? `${current} ${words}` : words;
      }
    }
    close();
  }
  return out;
}

/** What the record knows about how its text was made; null: it does not know. */
export function originOf(item: QueueItem): "local" | "cloud" | "subtitles" | null {
  if (item.reused) return null;
  // Rust says it in the summary of the stage: "Saved (subs en): …".
  if (/^(Saved|Already done) \(subs /.test(item.transcribe.detail ?? "")) return "subtitles";
  return item.madeBy ?? null;
}

const LATIN_LANGUAGES = ["en", "de", "es", "fr", "pt", "pl", "it", "nl", "tr"];

/** A rough look at the letters: is the text clearly not in the chosen language?
 * Only the alphabet is compared, and Russian against Ukrainian by the letters
 * one has and the other does not. A hint, never a verdict. */
export function languageMismatch(text: string, language: string | null): boolean {
  if (!language) return false;
  const sample = text.slice(0, 5000).toLowerCase();
  const count = (letters: RegExp) => sample.match(letters)?.length ?? 0;
  const latin = count(/\p{Script=Latin}/gu);
  const cyrillic = count(/\p{Script=Cyrillic}/gu);
  const letters = latin + cyrillic;
  // Too little to judge by.
  if (letters < 40) return false;
  if (LATIN_LANGUAGES.includes(language)) return cyrillic / letters > 0.8;
  if (language !== "ru" && language !== "uk") return false;
  if (latin / letters > 0.8) return true;
  const ukrainian = count(/[іїєґ]/g) / (cyrillic || 1);
  const russian = count(/[ыэъё]/g) / (cyrillic || 1);
  return language === "ru"
    ? ukrainian > 0.02 && ukrainian > russian
    : russian > 0.01 && ukrainian < 0.005;
}

/** The file's own name, and the folder it was in. */
export function nameAndFolder(path: string): { name: string; folder: string } {
  const cut = Math.max(path.lastIndexOf("\\"), path.lastIndexOf("/"));
  return { name: path.slice(cut + 1), folder: path.slice(0, Math.max(cut, 0)) || path };
}

/** Whether the record's file holds the text of one video of several. */
export function isOneOfMany(item: QueueItem): boolean {
  return (
    (item.subtasks?.length ?? 0) > 1 ||
    /^Saved \d+ transcript file\(s\)/.test(item.transcribe.detail ?? "")
  );
}
