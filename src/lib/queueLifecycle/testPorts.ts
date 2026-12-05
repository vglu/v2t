/** In-memory adapter of the two ports: every stage call waits for the test. */
import type { ArtifactRef, BrowserPreparedPayload, QueueItem } from "../../types/queue";
import { type AppSettings, defaultAppSettings } from "../../types/settings";
import { createQueue } from "./queue";
import type {
  AcquireResult,
  DiskFacts,
  Holding,
  JobRef,
  QueueLogEntry,
  StagePort,
  StoreLoad,
  TranscribeResult,
} from "./types";

export const settings = {
  ...defaultAppSettings,
  outputDir: "C:\\Out",
  /** The summary service is set up unless a test says otherwise. */
  geminiApiKey: "test-key",
  acquireConcurrency: 2,
  transcribeConcurrency: 2,
  maxPendingArtifacts: 4,
  maxPendingArtifactsMb: 100,
};

export const tick = () => new Promise<void>((r) => setTimeout(r, 0));

export type Call<A, R> = A & { resolve: (value: R) => void; reject: (e: unknown) => void };

function calls<A, R>() {
  const list: Array<Call<A, R>> = [];
  const next = (args: A) =>
    new Promise<R>((resolve, reject) => {
      list.push({ ...args, resolve, reject });
    });
  return { list, next };
}

/** An artifact as Rust would answer it; only tests build one in TypeScript. */
export const asArtifact = (wire: Record<string, unknown>) => wire as unknown as ArtifactRef;

export function artifact(id: string, bytesOnDisk = 4): ArtifactRef {
  return asArtifact({
    workDir: `C:\\Temp\\v2t-work-${id}`,
    wavPaths: ["a.wav"],
    sourceMediaFiles: [],
    sourceMediaFilesAreAudio: false,
    date: "2026-12-03",
    displayLabel: id,
    nTracks: 1,
    bytesOnDisk,
  });
}

export function browserPayload(id: string): BrowserPreparedPayload {
  return {
    tracks: [{ wavPath: "a.wav", transcriptPath: "a.txt", skipTranscribe: false }],
    workDir: `C:\\Temp\\v2t-work-${id}`,
    deleteAudioAfter: true,
    language: null,
    whisperModelId: "base",
    exportWebVtt: false,
  };
}

export function row(
  id: string,
  acquire: QueueItem["acquire"]["status"] = "pending",
  transcribe: QueueItem["transcribe"]["status"] = "pending",
  extra: Partial<QueueItem> = {},
): QueueItem {
  return {
    id,
    kind: "url",
    source: `https://example.com/${id}`,
    displayLabel: id,
    language: null,
    acquire: { status: acquire, attempts: 0 },
    transcribe: { status: transcribe, attempts: 0 },
    ...extra,
  };
}

export function present(item: { artifact?: unknown; browserPrepared?: unknown }): DiskFacts {
  return {
    artifact: item.artifact ? "present" : "none",
    browser: item.browserPrepared ? "present" : "none",
    briefVideoOutsideWorkDir: false,
  };
}

/** What `load_ui_queue_state` answers when every stored file is on disk. */
export function storedState<T extends { id: string; artifact?: unknown; browserPrepared?: unknown }>(
  items: T[],
) {
  return { items, disk: Object.fromEntries(items.map((it) => [it.id, present(it)])) };
}

export function loaded(
  items: QueueItem[],
  disk: Record<string, DiskFacts> = {},
  unreadRows = 0,
): StoreLoad {
  return {
    status: "loaded",
    items,
    disk: { ...storedState(items).disk, ...disk },
    unreadRows,
  };
}

export function harness(ports: Pick<StagePort, "noSpeech"> = {}) {
  const acquire = calls<{ job: JobRef; language: string | null }, AcquireResult>();
  const transcribe = calls<
    { job: JobRef; holding: Holding; language: string | null; stopped: () => boolean },
    TranscribeResult
  >();
  const brief = calls<{ job: JobRef; transcriptPath: string; video: string | null }, string>();
  const cancel = calls<{ itemId: string; scope: string }, void>();
  const releaseSlot = calls<{ itemId: string }, void>();
  const release = calls<{ itemId: string; holding: Holding }, void>();
  /** Set to false to answer a call by hand. */
  const auto = { cancel: true, releaseSlot: true, release: true };

  /** The settings of every acquire call, in order. */
  const acquireSettings: AppSettings[] = [];

  /** The settings of every transcribe call, in order. */
  const transcribeSettings: AppSettings[] = [];

  const stages: StagePort = {
    ...ports,
    acquire:(job, s) => {
      acquireSettings.push(s);
      return acquire.next({ job, language: s.language });
    },
    transcribe: (job, holding, s, stopped) => {
      transcribeSettings.push(s);
      return transcribe.next({ job, holding, language: s.language, stopped });
    },
    brief: (job, transcriptPath, video) => brief.next({ job, transcriptPath, video }),
    cancel: (itemId, scope) => {
      const done = cancel.next({ itemId, scope });
      if (auto.cancel) cancel.list[cancel.list.length - 1].resolve();
      return done;
    },
    releaseSlot: (itemId) => {
      const done = releaseSlot.next({ itemId });
      if (auto.releaseSlot) releaseSlot.list[releaseSlot.list.length - 1].resolve();
      return done;
    },
    release: (itemId, holding) => {
      const done = release.next({ itemId, holding });
      if (auto.release) release.list[release.list.length - 1].resolve();
      return done;
    },
  };

  const stored: { load: StoreLoad; saved: Array<readonly QueueItem[]> } = {
    load: loaded([]),
    saved: [],
  };
  const log: QueueLogEntry[] = [];
  let ids = 0;
  const queue = createQueue({
    stages,
    store: {
      load: async () => stored.load,
      save: async (items) => {
        stored.saved.push(items);
      },
    },
    newId: () => `id${++ids}`,
    log: (entry) => log.push(entry),
  });

  const items = () => queue.getSnapshot().items;
  const item = (id: string) => items().find((it) => it.id === id)!;

  return {
    queue,
    stored,
    log,
    auto,
    items,
    item,
    acquire: acquire.list,
    acquireSettings,
    transcribeSettings,
    transcribe: transcribe.list,
    brief: brief.list,
    cancel: cancel.list,
    releaseSlot: releaseSlot.list,
    release: release.list,
    /** Load the given rows as the stored queue. */
    async seed(...rows: QueueItem[]) {
      stored.load = loaded(rows);
      await queue.load();
    },
  };
}
