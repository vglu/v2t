import type { AppSettings } from "../../types/settings";
import type { BrowserTrackInfo } from "../../types/job";
import type {
  ArtifactRef,
  BrowserPreparedPayload,
  QueueItem,
  SubtaskStatus,
} from "../../types/queue";

/** The files a row keeps between the stages. */
export type Holding = { artifact: ArtifactRef } | { browser: BrowserPreparedPayload };

export type JobRef = {
  id: string;
  jobIndex: number;
  source: string;
  sourceKind: "url" | "file";
  displayLabel: string;
};

export type AcquireResult =
  | { kind: "ready"; artifact: ArtifactRef }
  | { kind: "browserPrepared"; payload: BrowserPreparedPayload }
  | { kind: "completed"; transcriptPath: string; summary: string }
  | { kind: "failed"; message: string }
  | { kind: "cancelled" };

type Unfinished = {
  /** Set when the text was written and only a later step failed. */
  transcriptPath?: string | null;
  holding: "kept" | "missing";
  /** Browser tracks replanned by this attempt. */
  browserTracks?: BrowserTrackInfo[];
};

export type TranscribeResult =
  | { kind: "done"; transcriptPath: string; summary: string; briefVideo?: string | null }
  | ({ kind: "failed"; message: string } & Unfinished)
  | ({ kind: "cancelled" } & Unfinished);

export type CancelScope = "acquire" | "transcribe" | "brief" | "item";

export interface StagePort {
  acquire(job: JobRef, settings: AppSettings): Promise<AcquireResult>;
  /** `stopped` is read only by the browser transcription of the adapter. */
  transcribe(
    job: JobRef,
    holding: Holding,
    settings: AppSettings,
    stopped: () => boolean,
  ): Promise<TranscribeResult>;
  brief(
    job: JobRef,
    transcriptPath: string,
    video: string | null,
    settings: AppSettings,
  ): Promise<string>;
  cancel(itemId: string, scope: CancelScope): Promise<void>;
  /** Frees the cancel slot and the reserved names; the files stay. */
  releaseSlot(itemId: string): Promise<void>;
  /** Release (GLOSSARY): deletes the files. Rejects when it cannot. */
  release(itemId: string, holding: Holding): Promise<void>;
}

/** What is on disk for a stored row. */
export type DiskFacts = {
  artifact: "present" | "missing" | "none";
  browser: "present" | "missing" | "none";
  briefVideoOutsideWorkDir: boolean;
};

export type StoreLoad =
  | {
      status: "loaded";
      items: QueueItem[];
      disk: Record<string, DiskFacts>;
      unreadRows: number;
    }
  | { status: "unavailable" }
  | { status: "failed"; error: string };

export interface StorePort {
  load(): Promise<StoreLoad>;
  save(items: readonly QueueItem[]): Promise<void>;
}

export type QueueLogEntry =
  | { kind: "stageError"; stage: "acquire" | "transcribe"; message: string; label: string }
  | { kind: "releaseError"; message: string; label: string }
  | { kind: "loadFailed"; error: string }
  | { kind: "restored"; count: number }
  | { kind: "unreadRows"; count: number }
  | { kind: "saveFailed"; error: string }
  | { kind: "briefStarted"; label: string }
  | { kind: "briefSaved"; label: string; path: string }
  | { kind: "briefCancelled"; label: string }
  | { kind: "briefFailed"; label: string; message: string };

export type QueuePorts = {
  stages: StagePort;
  store: StorePort;
  newId: () => string;
  log: (entry: QueueLogEntry) => void;
};

export type NewSource = Pick<QueueItem, "kind" | "source" | "displayLabel">;

export type BackendEvent =
  | {
      type: "playlistResolved";
      jobId: string;
      playlistTitle?: string | null;
      subtasks: Array<{ id: string; index: number; title: string; originalUrl: string }>;
    }
  | {
      type: "subtaskStatus";
      jobId: string;
      subtaskIndex: number;
      status: SubtaskStatus;
      reason?: string | null;
    }
  | {
      type: "settingNotApplied";
      jobId: string;
      field: string;
      reasonCode: string;
    };

export type Outcome =
  | { ok: true }
  | {
      ok: false;
      reason: "running" | "busy" | "notAllowed" | "nothingToRun" | "notLoaded" | "releaseFailed";
    };

export type QueueSnapshot = {
  items: readonly QueueItem[];
  load: { status: "loading" | "failed" | "ready"; error: string | null };
  running: boolean;
  /** A stage, a cancellation or a release is in progress. */
  busyItemIds: ReadonlySet<string>;
  /** A repeat of Brief is in progress. */
  briefItemIds: ReadonlySet<string>;
};

export interface Queue {
  subscribe(listener: () => void): () => void;
  getSnapshot(): QueueSnapshot;
  load(): Promise<void>;
  add(sources: NewSource[], language: string | null): void;
  setLanguage(itemId: string, language: string | null): Outcome;
  start(settings: AppSettings, options: { canDownloadUrls: boolean }): Promise<Outcome>;
  stop(scope: "downloads" | "transcription" | "all"): void;
  retry(itemId: string, stage: "acquire" | "transcribe"): Promise<Outcome>;
  retryBrief(itemId: string, settings: AppSettings): Promise<Outcome>;
  cancelBrief(itemId: string): void;
  clearDone(): void;
  clearAll(): Promise<Outcome>;
  applyBackendEvent(event: BackendEvent): void;
}
