/**
 * Tabs of an open record (card 212, ADR 0014): "Summary | Text". The summary is an
 * optional part of ONE record, so its tab exists only when there is a summary or a
 * service that can make one. The tab chosen last is kept for the session only.
 */
import type { QueueItem } from "../types/queue";

export type RecordTab = "summary" | "text";

/** The tab the user picked per record, in memory: gone with the session. */
const chosen = new Map<string, RecordTab>();

export const rememberTab = (itemId: string, tab: RecordTab) => {
  chosen.set(itemId, tab);
};

/** Forgets every choice (tests, and a new session). */
export const forgetTabs = () => chosen.clear();

/** The summary tab appears with a summary, or with a service to make one. */
export const summaryTabShown = (opts: {
  scenario: QueueItem["scenario"];
  hasSummary: boolean;
  serviceReady: boolean;
}) => opts.scenario === "summary" || opts.hasSummary || opts.serviceReady;

/** The tab that opens: the one the user chose, else the one of the mode of the record. */
export function openTab(item: Pick<QueueItem, "id" | "scenario">, summaryShown: boolean): RecordTab {
  if (!summaryShown) return "text";
  return chosen.get(item.id) ?? (item.scenario === "summary" ? "summary" : "text");
}
