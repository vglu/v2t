import type { ArtifactRef } from "./queue";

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

/** Matches Rust `AcquireOutcome` (serde tag `kind`, camelCase). */
export type AcquireOutcome =
  | ({ kind: "ready" } & ArtifactRef)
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
