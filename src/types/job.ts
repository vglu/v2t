/** Matches Rust `ProcessQueueItemResult` (serde camelCase). */
export type ProcessQueueItemResult = {
  transcriptPath: string;
  summary: string;
  /** Brief video that outlives the artifact; absent when there is none. */
  briefVideo?: string;
};

/** Matches Rust `StageFailure`, what `transcribe_artifact` rejects with. */
export type StageFailure = {
  message: string;
  cancelled: boolean;
  /** Set when the text was written and only a later step failed. */
  transcriptPath: string | null;
  artifact: "kept" | "missing";
};

export class StageError extends Error {
  constructor(readonly failure: StageFailure) {
    super(failure.message);
    this.name = "StageError";
  }
}

export type BrowserTrackInfo = {
  wavPath: string;
  transcriptPath: string;
  skipTranscribe: boolean;
};

/** Matches Rust `AcquiredArtifact` (serde camelCase). */
export type AcquiredArtifact = {
  workDir: string;
  wavPaths: string[];
  /** Absolute paths to the source media files produced by yt-dlp / ffmpeg. */
  sourceMediaFiles: string[];
  sourceMediaFilesAreAudio: boolean;
  /** Remote enrichment fetched during Acquire; used by the info-sidecar writer. */
  remoteMediaInfo?: unknown | null;
  /** UTC date string (YYYY-MM-DD) used in output file names. */
  date: string;
  displayLabel: string;
  /** Number of wav tracks produced by Acquire. */
  nTracks: number;
  /** Approximate size of all wav files, for backpressure accounting (bytes). */
  bytesOnDisk: number;
  /** Path to video kept for Brief frame extraction (populated when generateBrief=true). */
  videoForBrief?: string | null;
};

/** Matches Rust `AcquireOutcome` (serde tag `kind`, camelCase). */
export type AcquireOutcome =
  | ({ kind: "ready" } & AcquiredArtifact)
  | {
      kind: "completed";
      transcriptPath: string;
      summary: string;
    }
  | {
      kind: "browserPrepared";
      tracks: BrowserTrackInfo[];
      workDir: string;
      deleteAudioAfter: boolean;
      language: string | null;
      whisperModelId: string;
      exportWebVtt: boolean;
    };

/** Matches Rust `ProcessQueueItemOutcome` (serde tag `kind`, camelCase). */
export type ProcessQueueItemOutcome =
  | { kind: "done"; transcriptPath: string; summary: string }
  | {
      kind: "browserPrepared";
      tracks: BrowserTrackInfo[];
      workDir: string;
      deleteAudioAfter: boolean;
      language: string | null;
      whisperModelId: string;
      exportWebVtt: boolean;
    };

export type QueueJobProgressPayload = {
  jobId: string;
  phase: string;
  message: string;
};
