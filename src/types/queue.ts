export type QueueJobKind = "file" | "url" | "folder";

/** Snapshot of the latest `queue-job-progress` event from the backend. */
export type JobProgressSnapshot = {
  phase: string;
  message: string;
  subtaskIndex?: number;
  subtaskTotal?: number;
  /** 0..=100, in 5%-buckets when coming from yt-dlp. */
  subtaskPercent?: number;
};

export type StageStatus =
  | "pending"
  | "waiting"
  | "running"
  | "done"
  | "error"
  | "unsupported"
  | "cancelled";

/** Same labels as Rust `DownloadFailureKind::label()`. */
export type DownloadFailureKind =
  | "rateLimited"
  | "ipBlocked"
  | "serviceUnavailable"
  | "forbidden"
  | "unsupported"
  | "unavailable"
  | "extractorStale"
  | "noJsRuntime"
  | "cookieStore"
  | "signInRequired"
  | "stalled"
  | "other";

export type StageState = {
  status: StageStatus;
  /** Human-readable status detail (error text, cancellation reason, etc.). */
  detail?: string;
  /** Number of times this stage was started by UI (initial + retries). */
  attempts: number;
  /** Epoch ms; for status="waiting" — when can be retried again. */
  nextAttemptAt?: number;
  /** Classification of the latest acquire-stage error (for retry UX). */
  failureKind?: DownloadFailureKind;
  /** Epoch ms of the latest error: a download made after it may have solved it (card 116). */
  failedAt?: number;
};

/** One video inside a YouTube playlist, after pre-resolve. */
export type SubtaskStatus = "pending" | "running" | "done" | "skipped" | "error";

export type SubtaskState = {
  id: string;
  /** 1-based playlist index (matches `subtask_index` in `subtask-status` events). */
  index: number;
  title: string;
  originalUrl: string;
  status: SubtaskStatus;
  /** Reason for `skipped` (e.g. "already done") or `error` (the failure message). */
  reason?: string;
};

/**
 * What Acquire left on disk. Rust alone defines it (`job.rs::AcquiredArtifact`);
 * TypeScript carries it back unchanged and reads only these fields.
 */
export type ArtifactRef = {
  readonly workDir: string;
  /** Approximate size of the audio, for the cap on held files. */
  readonly bytesOnDisk: number;
  /** Video kept for Brief frame extraction. */
  readonly videoForBrief?: string | null;
} & { readonly __brand: "artifact" };

export type BrowserPreparedPayload = {
  tracks: Array<{
    wavPath: string;
    transcriptPath: string;
    skipTranscribe: boolean;
  }>;
  workDir: string;
  deleteAudioAfter: boolean;
  language: string | null;
  whisperModelId: string;
  exportWebVtt: boolean;
};

/** Why a summary failed, in the cases the screen has words for. */
export type SummaryReason = "consent" | "transcript" | "key" | "limit" | "network" | "other";

/** What the user wants of a record: the text, or the text and its summary. */
export type Scenario = "text" | "summary";

export type QueueItem = {
  id: string;
  /** A job of the REST API (card 220): shown here, run by Rust, never stored. */
  api?: true;
  /** Absent in older saved queues: "text". */
  scenario?: Scenario;
  /** Why the finished text of a "summary" record has no summary. */
  summaryIssue?: "summaryNotConfigured" | "summaryFailed";
  /** Said with `summaryFailed`. */
  summaryReason?: SummaryReason;
  kind: QueueJobKind;
  /** Path or URL — passed to backend pipeline later */
  source: string;
  displayLabel: string;
  /** The job the record was added with (card 139): the same for all added in one go. */
  groupId?: string;
  /** The name of that job: a folder or a channel. Without one it is told by its size. */
  groupTitle?: string;
  /** When the record was added, epoch ms. Older saved queues have none. */
  createdAt?: number;
  /** Where the speech was recognised, as the run that wrote the text had it. */
  madeBy?: "local" | "cloud";
  /** The host of the online service that heard it, when `madeBy` is "cloud". */
  madeByHost?: string;
  /** The finished text has no words in it: nothing to call a success. */
  noSpeech?: boolean;
  /** The last run found a finished result on disk and wrote nothing. */
  reused?: boolean;
  /** Asked to make the result again: the next run does not reuse a finished one. */
  redo?: boolean;
  /** Spoken-language override for this item. null = automatic detection. */
  language: string | null;
  /** With `language` null: the language the transcription heard (card 135). */
  detectedLanguage?: string;
  acquire: StageState;
  transcribe: StageState;
  artifact?: ArtifactRef;
  /** Given at the first run, unique in the queue; `{index}` in output names. */
  jobIndex?: number;
  /** Brief video outside the work dir, kept after the artifact was released. */
  briefVideo?: string | null;
  /** Filled when transcribe stage is `done` — path to primary .txt transcript */
  transcriptPath?: string | null;
  /** When acquire stage ends with BrowserWhisper mode, we keep WASM input here. */
  browserPrepared?: BrowserPreparedPayload;
  /** Resolved playlist title from `playlist-resolved` (URL jobs only). */
  playlistTitle?: string;
  /** Resolved playlist entries; populated by `playlist-resolved`, then mutated by `subtask-status` events. */
  subtasks?: SubtaskState[];
  /** What the job was asked for and will not write (`setting-not-applied`). */
  reasons?: Array<{ field: string; reasonCode: string }>;
};

/** Derived queue-level status for backward-compatible table rendering. */
export type QueueItemStatus =
  | "pending"
  | "waiting"
  | "running"
  | "done"
  | "error"
  | "unsupported"
  | "cancelled";

export function itemStatus(item: QueueItem): QueueItemStatus {
  if (
    item.acquire.status === "error" ||
    item.transcribe.status === "error"
  ) {
    return "error";
  }
  if (item.acquire.status === "unsupported") return "unsupported";
  if (item.transcribe.status === "done") return "done";
  if (item.acquire.status === "cancelled") return "cancelled";
  if (item.transcribe.status === "cancelled") return "cancelled";
  if (item.acquire.status === "waiting") return "waiting";
  // Downloaded, waiting for a transcription slot (or queue start).
  if (item.acquire.status === "done" && item.transcribe.status === "pending") {
    return "waiting";
  }
  if (item.acquire.status === "running" || item.transcribe.status === "running")
    return "running";
  if (item.acquire.status === "pending" || item.transcribe.status === "pending")
    return "pending";
  // Fallback: any unexpected value.
  return "pending";
}
