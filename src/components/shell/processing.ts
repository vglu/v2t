/** What is known about the work on a record, for the words of the screen (card 97). */
import { entryPhase, type ShownStatus, summaryStateOf } from "../../lib/entryPhase";
import type { JobProgressSnapshot, QueueItem } from "../../types/queue";

export { type ShownStatus, waitsForConsent } from "../../lib/entryPhase";

/**
 * The state of a record as it is told, from what the record itself stores (card 201).
 * Boundary: the feed and the job screen deliberately take the summary state from the
 * record's fields only (no `known`). The live state (running, incomplete on disk) is
 * known only to an open record; full parity of the feed is card 208.
 */
export const shownStatus = (item: QueueItem): ShownStatus =>
  entryPhase(item, summaryStateOf(item)).shown;

/** "Part 2 of 5": parts of a summary are parts of the recording, and are said so. */
export const partKey = (stage: Stage) =>
  stage === "summarising" ? "processing.part_of_recording" : "processing.part";

export type Stage = "downloading" | "preparing" | "transcribing" | "summarising" | "waitingTurn" | "recordAudio";

export type Processing = {
  stage: Stage;
  /** 0..100; absent when nothing says how far it is. */
  percent?: number;
  part?: { n: number; total: number };
};

const PREPARING = new Set(["ffmpeg", "audio-save", "prepare", "browser", "model"]);

const isSummary = (phase: string) => phase.startsWith("brief-") && phase !== "brief-video";

function stageOf(item: QueueItem, phase: string, briefRunning: boolean): Stage | null {
  if (briefRunning) return "summarising";
  if (item.acquire.status === "running") {
    // The text is saved; only the sound for the player is still coming.
    if (phase === "record-audio") return "recordAudio";
    // What a job of the API fetches before it runs.
    if (phase === "download") return "downloading";
    // "prepare" is said before the download of a link begins.
    if (item.kind !== "url") return "preparing";
    return PREPARING.has(phase) && phase !== "prepare" ? "preparing" : "downloading";
  }
  if (item.transcribe.status === "running") {
    if (isSummary(phase)) return "summarising";
    return phase === "model" ? "preparing" : "transcribing";
  }
  return item.acquire.status === "done" && item.transcribe.status === "pending"
    ? "waitingTurn"
    : null;
}

/** Null when no work is going on. Never an estimate of the time left. */
export function processingOf(
  item: QueueItem,
  progress: JobProgressSnapshot | undefined,
  briefRunning: boolean,
): Processing | null {
  const phase = progress?.phase ?? "";
  const stage = stageOf(item, phase, briefRunning);
  if (!stage) return null;
  if (stage === "waitingTurn" || !progress) return { stage };

  const text = progress.message;
  const whisper = phase === "whisper" ? /^Local Whisper: (\d{1,3})%/.exec(text)?.[1] : undefined;
  const raw = progress.subtaskPercent ?? (whisper === undefined ? undefined : Number(whisper));
  const percent = raw === undefined ? undefined : Math.min(100, Math.max(0, Math.round(raw)));

  // A track of the transcription, or a part of a long text being summarised.
  const track =
    /\btrack (\d+)\/(\d+)/.exec(text) ??
    (phase === "brief-part" ? /\bpart (\d+) of (\d+)/i.exec(text) : null);
  const n = progress.subtaskIndex ?? (track ? Number(track[1]) : undefined);
  const total = progress.subtaskTotal ?? (track ? Number(track[2]) : undefined);
  const part = n !== undefined && total !== undefined && total > 1 ? { n, total } : undefined;
  return { stage, percent, part };
}

/** Whether Continue after a stop goes on from what is kept (`Queue.resume`). */
export const keepsWork = (item: QueueItem): boolean =>
  item.acquire.status === "done" && Boolean(item.artifact || item.browserPrepared);
