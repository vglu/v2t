/** Card 138: a language not written in Cyrillic chosen for files named in Cyrillic. */
import type { QueueItem } from "../types/queue";

const CYRILLIC_SPEECH = new Set(["ru", "uk", "be", "bg", "sr", "mk", "kk", "ky", "tg", "mn"]);

const letters = (text: string, script: RegExp) => text.match(script)?.length ?? 0;

const namedInCyrillic = (item: QueueItem) =>
  letters(item.displayLabel, /\p{Script=Cyrillic}/gu) > letters(item.displayLabel, /\p{Script=Latin}/gu);

/** The waiting records whose language looks wrong, and that language; null when
 * their file names do not say so. Links have no file name. */
export function speechMismatch(
  waiting: readonly QueueItem[],
): { language: string; records: QueueItem[] } | null {
  const records = waiting.filter((it) => it.language && !CYRILLIC_SPEECH.has(it.language));
  const files = records.filter((it) => it.kind === "file");
  const cyrillic = files.filter(namedInCyrillic);
  if (cyrillic.length * 2 <= files.length) return null;
  return { language: cyrillic[0].language!, records };
}
