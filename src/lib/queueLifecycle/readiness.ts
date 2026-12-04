/**
 * What a record still lacks, judged by its own input and scenario (card 91):
 * a local file needs no yt-dlp, a text record needs no language model.
 */
import type { QueueItem } from "../../types/queue";
import type { AppSettings } from "../../types/settings";
import { briefServiceReady } from "../briefService";

export type MissingCode = "ytDlpMissing" | "summaryNotConfigured";

export function missingFor(
  item: QueueItem,
  settings: AppSettings,
  tools: { ytDlpAvailable: boolean },
): MissingCode[] {
  const missing: MissingCode[] = [];
  if (item.kind === "url" && item.acquire.status !== "done" && !tools.ytDlpAvailable) {
    missing.push("ytDlpMissing");
  }
  if (item.scenario === "summary" && !briefServiceReady(settings)) {
    missing.push("summaryNotConfigured");
  }
  return missing;
}
