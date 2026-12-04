/** What a record still lacks, by its own input. Not written yet (card 91). */
import type { QueueItem } from "../../types/queue";
import type { AppSettings } from "../../types/settings";

export type MissingCode = "ytDlpMissing" | "summaryNotConfigured";

export function missingFor(
  _item: QueueItem,
  _settings: AppSettings,
  _tools: { ytDlpAvailable: boolean },
): MissingCode[] {
  return [];
}
