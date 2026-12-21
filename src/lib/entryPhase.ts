/**
 * The one phase of a record (card 201, ADR 0014 "State model and verbs").
 * Prepared -> Queued -> Working (Download / Recognise / Summary) -> Done, plus
 * Attention (error or stop) and No speech. The summary is a separate flag of a
 * finished record. Every place that tells the state of a record asks here.
 */
import { itemStatus, type QueueItem, type QueueItemStatus } from "../types/queue";

export type EntryPhaseName =
  | "prepared"
  | "queued"
  | "working"
  | "done"
  | "attention"
  | "no_speech";

export type WorkStage = "download" | "recognise" | "summary";
export type AttentionKind = "error" | "stopped" | "unsupported";

/** The summary of a finished record: none / in progress / ready / incomplete / failed / awaits consent. */
export type SummaryState = "none" | "working" | "ready" | "incomplete" | "failed" | "consent";

/** What the disk has of the summary, once the summary screen has asked. */
export type SummaryKept = "whole" | "incomplete" | "none";

/** The state of a record as the screens word it (the keys of `status.*`). */
export type ShownStatus =
  | QueueItemStatus
  | "text_only"
  | "incomplete"
  | "waits_consent"
  | "no_speech";

export type EntryPhase = {
  phase: EntryPhaseName;
  /** Only while `phase` is "working". */
  stage?: WorkStage;
  /** Only while `phase` is "attention". */
  attention?: AttentionKind;
  /** "none" unless the record is finished. */
  summary: SummaryState;
  /** The word of the screens for this phase. */
  shown: ShownStatus;
};

/** The summary was refused only for want of a permission to send. */
export const waitsForConsent = (item: QueueItem) =>
  item.summaryIssue === "summaryFailed" && item.summaryReason === "consent";

/** The state of the summary from what the record stores, and what is known beyond it. */
export function summaryStateOf(
  item: QueueItem,
  known: { running?: boolean; kept?: SummaryKept } = {},
): SummaryState {
  if (item.scenario !== "summary") return known.running ? "working" : "none";
  if (known.running) return "working";
  if (known.kept === "incomplete") return "incomplete";
  if (known.kept === "whole") return "ready";
  if (known.kept === "none" && !waitsForConsent(item)) return "failed";
  if (!item.summaryIssue) return "ready";
  return waitsForConsent(item) ? "consent" : "failed";
}

const SUMMARY_SHOWN: Record<SummaryState, ShownStatus> = {
  none: "done",
  ready: "done",
  working: "running",
  incomplete: "incomplete",
  failed: "text_only",
  consent: "waits_consent",
};

/**
 * One phase for a record. The logic is shared by every screen; the inputs may differ:
 * the open record adds the live summary state (running, kept on disk), the feed does not
 * (card 208 decides how the feed shows it).
 */
export function entryPhase(item: QueueItem, summary: SummaryState): EntryPhase {
  const status = itemStatus(item);
  switch (status) {
    case "pending":
      return { phase: "prepared", summary: "none", shown: status };
    case "waiting":
      return { phase: "queued", summary: "none", shown: status };
    case "running":
      return {
        phase: "working",
        stage: item.acquire.status === "running" ? "download" : "recognise",
        summary: "none",
        shown: status,
      };
    case "error":
      return { phase: "attention", attention: "error", summary: "none", shown: status };
    case "cancelled":
      return { phase: "attention", attention: "stopped", summary: "none", shown: status };
    case "unsupported":
      return { phase: "attention", attention: "unsupported", summary: "none", shown: status };
    case "done":
      if (item.noSpeech) return { phase: "no_speech", summary: "none", shown: "no_speech" };
      if (summary === "working") {
        return { phase: "working", stage: "summary", summary, shown: SUMMARY_SHOWN[summary] };
      }
      return { phase: "done", summary, shown: SUMMARY_SHOWN[summary] };
  }
}
