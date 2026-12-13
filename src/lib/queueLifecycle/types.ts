import type { AppSettings } from "../../types/settings";
import type { BrowserTrackInfo } from "../../types/job";
import type {
  ArtifactRef,
  BrowserPreparedPayload,
  QueueItem,
  Scenario,
  SubtaskStatus,
} from "../../types/queue";
import type { MissingCode } from "./readiness";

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
  | {
      kind: "done";
      transcriptPath: string;
      summary: string;
      briefVideo?: string | null;
      /** The language heard when none was chosen (card 135). */
      detectedLanguage?: string | null;
    }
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
  /** Whether the written text has no words in it; false when it cannot be read. */
  noSpeech?(itemId: string, transcriptPath: string): Promise<boolean>;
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
  | { kind: "summaryNotConfigured"; label: string }
  /** What a record lacks when Start is asked. */
  | { kind: "missing"; code: MissingCode; label: string }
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

/** The sources are one job, if more than one row comes of them. */
export type NewGroup = { title?: string; scenario?: Scenario };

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
  /** The text is written; the summary made with it is not. */
  | { type: "summaryFailed"; jobId: string; detail?: string }
  /** The finished text of a record turned out to have no words. */
  | { type: "noSpeech"; jobId: string }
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
      reason:
        | "running"
        | "busy"
        | "notAllowed"
        | "nothingToRun"
        | "notLoaded"
        | "releaseFailed"
        | "notConfirmed"
        | "summaryNotConfigured";
    };

/** Ids of the rows added, and of finished rows that already have an incoming source. */
export type AddResult = { added: string[]; existing: string[] };

export type QueueSnapshot = {
  items: readonly QueueItem[];
  load: { status: "loading" | "failed" | "ready"; error: string | null };
  running: boolean;
  /** A stage, a cancellation or a release is in progress. */
  busyItemIds: ReadonlySet<string>;
  /** A repeat of Brief is in progress. */
  briefItemIds: ReadonlySet<string>;
  /** The rows of the run in progress; empty when none runs. */
  runItemIds: ReadonlySet<string>;
};

export interface Queue {
  subscribe(listener: () => void): () => void;
  getSnapshot(): QueueSnapshot;
  load(): Promise<void>;
  /** A source a finished row already has is not added again (see `redo`). */
  add(
    sources: NewSource[],
    language: string | null,
    scenario?: Scenario,
    group?: NewGroup,
  ): AddResult;
  setLanguage(itemId: string, language: string | null): Outcome;
  /** For the unfinished rows saved without a scenario; call once the settings are read. */
  applyDefaultScenario(scenario: Scenario): void;
  /** For the rows no stage has started on. */
  setScenarioForPending(scenario: Scenario): void;
  /** What these rows are to get; a finished text keeps what it has. */
  setScenario(ids: readonly string[], scenario: Scenario): void;
  /** `only` limits the run to these rows. */
  start(
    settings: AppSettings,
    options: { canDownloadUrls: boolean; only?: readonly string[] },
  ): Promise<Outcome>;
  /** Take one row out. Its work is cancelled first; result files stay. */
  remove(itemId: string): Promise<Outcome>;
  /** A stopped row waits for Start again; what is done is not done again. */
  resume(itemId: string): Outcome;
  /** A finished row is made again, into new files; with `language`, in that language. */
  redo(itemId: string, language?: string | null): Outcome;
  stop(scope: "downloads" | "transcription" | "all"): void;
  /** Stop one row; the others of the run go on. */
  stopItem(itemId: string): void;
  stopItems(ids: readonly string[]): void;
  /** `remove` for several rows: nothing of them starts meanwhile. Returns the ids
   * that stay because their files could not be freed. */
  removeMany(ids: readonly string[]): Promise<string[]>;
  retry(itemId: string, stage: "acquire" | "transcribe"): Promise<Outcome>;
  /** The summary stage alone, over the finished text; recognises nothing. */
  retryBrief(itemId: string, settings: AppSettings): Promise<Outcome>;
  /** A finished record becomes a "summary" one and gets its summary. */
  makeSummary(itemId: string, settings: AppSettings): Promise<Outcome>;
  cancelBrief(itemId: string): void;
  clearDone(): void;
  /** Refused without `confirmed`: the caller has to ask the user first. */
  clearAll(confirmation?: { confirmed: boolean }): Promise<Outcome>;
  applyBackendEvent(event: BackendEvent): void;
}
