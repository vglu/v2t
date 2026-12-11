/**
 * One run: its membership is fixed at Start, one loop (`pump`) decides what to
 * start next, and the run ends when no effect is left and nothing can start.
 */
import type { AppSettings } from "../../types/settings";
import type { QueueItem } from "../../types/queue";
import { serviceLabel } from "../addInput";
import { briefServiceReady, isLocalAddress } from "../briefService";
import type { AcquireResult, Holding, JobRef, QueuePorts, TranscribeResult } from "./types";

export type Run = {
  settings: AppSettings;
  /** Item id → job index: the one the row got at its first run, else a number
   * no row of the queue holds. Output names depend on it. */
  members: ReadonlyMap<string, number>;
  stopDownloads: boolean;
  stopTranscription: boolean;
  /** Rows stopped one by one: nothing more starts for them in this run. */
  stopped: Set<string>;
  acquiring: Set<string>;
  transcribing: Set<string>;
  /** Rows paused with files by this run: they keep their place under the cap. */
  paused: Set<string>;
  /** Every started stage, cancellation and slot release that has not settled. */
  effects: Set<Promise<void>>;
  finish: () => void;
};

/** What the run needs from the queue that owns the state. */
export type Host = {
  ports: QueuePorts;
  items: () => readonly QueueItem[];
  find: (id: string) => QueueItem | undefined;
  update: (id: string, change: (item: QueueItem) => QueueItem) => void;
  setBusy: (id: string, busy: boolean) => void;
  ended: (run: Run) => void;
  /** Free the files a removed row held, or those a late answer brought for it. */
  drop: (item: QueueItem, holding: Holding | null) => Promise<void>;
  /** A summary of the row's finished text. */
  brief: (id: string, settings: AppSettings) => Promise<unknown>;
  /** The row as it was when it was removed. */
  removed: (id: string) => QueueItem | undefined;
};

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

export function holdingOf(item: QueueItem): Holding | null {
  if (item.browserPrepared) return { browser: item.browserPrepared };
  return item.artifact ? { artifact: item.artifact } : null;
}

export function jobRef(item: QueueItem, jobIndex: number): JobRef {
  return {
    id: item.id,
    jobIndex,
    source: item.source,
    sourceKind: item.kind === "url" ? "url" : "file",
    displayLabel: item.displayLabel,
  };
}

const wantsAcquire = (item: QueueItem) =>
  item.acquire.status === "pending" || item.acquire.status === "waiting";

const wantsTranscribe = (item: QueueItem) =>
  item.acquire.status === "done" && item.transcribe.status === "pending";

/** Occupancy is derived from the state; there are no counters (I7). */
function hasCapacity(host: Host, run: Run): boolean {
  let count = 0;
  let bytes = 0;
  for (const item of host.items()) {
    if (!run.members.has(item.id)) continue;
    const holds =
      (wantsTranscribe(item) && holdingOf(item) !== null) ||
      run.transcribing.has(item.id) ||
      (run.stopTranscription && run.paused.has(item.id) && holdingOf(item) !== null);
    if (run.acquiring.has(item.id)) count += 1;
    else if (holds) {
      count += 1;
      bytes += item.artifact?.bytesOnDisk ?? 0;
    }
  }
  return (
    count < run.settings.maxPendingArtifacts &&
    bytes < run.settings.maxPendingArtifactsMb * 1024 * 1024
  );
}

/** Keep the run alive until `effect` settles, whatever the row says (I3). */
export function track(host: Host, run: Run, effect: Promise<void>) {
  const tracked: Promise<void> = effect
    .catch(() => {})
    .then(() => {
      run.effects.delete(tracked);
      pump(host, run);
    });
  run.effects.add(tracked);
}

function members(host: Host, run: Run): QueueItem[] {
  return host.items().filter((it) => run.members.has(it.id));
}

/** Start whatever can start now (I8). Safe to call after any change. */
export function pump(host: Host, run: Run) {
  while (!run.stopDownloads && run.acquiring.size < run.settings.acquireConcurrency) {
    const next = members(host, run).find((it) => wantsAcquire(it) && !run.acquiring.has(it.id));
    if (!next) break;
    if (!hasCapacity(host, run)) {
      if (next.acquire.status !== "waiting") {
        host.update(next.id, (it) => ({
          ...it,
          acquire: { ...it.acquire, status: "waiting", detail: "transcription is behind" },
        }));
      }
      break;
    }
    startAcquire(host, run, next);
  }
  while (!run.stopTranscription && run.transcribing.size < run.settings.transcribeConcurrency) {
    const next = members(host, run).find(
      (it) => wantsTranscribe(it) && !run.transcribing.has(it.id),
    );
    if (!next) break;
    startTranscribe(host, run, next);
  }
  if (run.effects.size === 0) host.ended(run);
}

/** The settings of one job: those of the run, with what the row itself asks.
 * `generateBrief` here is what the stage is to do: the row's scenario, and only
 * where the language model can be asked. */
const jobSettings = (run: Run, item: QueueItem): AppSettings => ({
  ...run.settings,
  language: item.language,
  generateBrief: item.scenario === "summary" && briefServiceReady(run.settings),
  ...(item.redo && { redoExisting: true }),
});

function startAcquire(host: Host, run: Run, item: QueueItem) {
  const { id } = item;
  run.acquiring.add(id);
  host.setBusy(id, true);
  host.update(id, (it) => ({
    ...it,
    jobIndex: run.members.get(id),
    acquire: { status: "running", attempts: it.acquire.attempts + 1 },
  }));
  const job = jobRef(item, run.members.get(id)!);
  const effect = async () => {
    let result: AcquireResult;
    try {
      result = await host.ports.stages.acquire(job, jobSettings(run, item));
    } catch (e) {
      result = { kind: "failed", message: message(e) };
    }
    // Subtitles and text recognition end here: the same rule for an empty text.
    const silent =
      result.kind === "completed" && (await heardNothing(host, id, result));
    run.acquiring.delete(id);
    host.setBusy(id, false);
    const gone = host.removed(id);
    if (gone) {
      const holding: Holding | null =
        result.kind === "ready"
          ? { artifact: result.artifact }
          : result.kind === "browserPrepared"
            ? { browser: result.payload }
            : null;
      await host.drop(gone, holding);
      return;
    }
    acquired(host, run, id, result, silent);
  };
  track(host, run, effect());
}

/** The summary stage of a "summary" row whose text is ready. The transcription
 * of an artifact makes it itself (`madeByStage`); subtitles, text recognition
 * and the in-app transcription do not, so it is asked for here. A model that is
 * not set up leaves the text ready and the reason on the row. */
function summarize(host: Host, run: Run, id: string, madeByStage = false) {
  const item = host.find(id);
  if (item?.scenario !== "summary") return;
  if (!briefServiceReady(run.settings)) {
    host.update(id, (it) => ({ ...it, summaryIssue: "summaryNotConfigured" }));
    host.ports.log({ kind: "summaryNotConfigured", label: item.displayLabel });
    return;
  }
  if (madeByStage || run.stopTranscription || run.stopped.has(id)) return;
  track(host, run, host.brief(id, run.settings).then(() => {}));
}

/** Whether the finished text has no words. One file of several says nothing
 * about the rest; a text that cannot be read is not called silent. */
async function heardNothing(
  host: Host,
  id: string,
  result: { transcriptPath: string; summary: string },
): Promise<boolean> {
  const several =
    (host.find(id)?.subtasks?.length ?? 0) > 1 ||
    /^Saved \d+ transcript file/.test(result.summary);
  if (several || !host.ports.stages.noSpeech) return false;
  return host.ports.stages.noSpeech(id, result.transcriptPath).catch(() => false);
}

/** A successful result is accepted even if Stop was pressed meanwhile (I4). */
function acquired(host: Host, run: Run, id: string, result: AcquireResult, silent: boolean) {
  const item = host.find(id);
  if (!item) return;
  const finish = (change: Partial<QueueItem>) =>
    host.update(id, (it) => ({
      ...it,
      ...change,
      acquire: { status: "done", attempts: it.acquire.attempts },
    }));

  if (result.kind === "failed" || result.kind === "cancelled") {
    const stopped = result.kind === "cancelled" || run.stopDownloads || run.stopped.has(id);
    host.update(id, (it) => ({
      ...it,
      acquire: {
        ...it.acquire,
        status: stopped ? "cancelled" : "error",
        detail: stopped ? "Cancelled" : result.message,
        failedAt: stopped ? undefined : Date.now(),
      },
    }));
    if (!stopped) {
      host.ports.log({
        kind: "stageError",
        stage: "acquire",
        message: result.message,
        label: item.displayLabel,
      });
    }
    return;
  }
  if (result.kind === "completed") {
    finish({
      redo: undefined,
      transcriptPath: result.transcriptPath,
      transcribe: { ...item.transcribe, status: "done", detail: result.summary },
      ...(silent && { noSpeech: true }),
    });
    // Nothing to make a summary of.
    if (!silent) summarize(host, run, id);
    return;
  }

  const paused = run.stopTranscription || run.stopped.has(id);
  if (paused) run.paused.add(id);
  const transcribe: QueueItem["transcribe"] = {
    ...item.transcribe,
    status: paused ? "cancelled" : "pending",
    detail: paused ? "Cancelled" : "Waiting for transcription…",
  };
  if (result.kind === "ready") {
    finish({ artifact: result.artifact, transcribe });
    return;
  }
  finish({ browserPrepared: result.payload, transcriptPath: null, transcribe });
  // Nothing will transcribe it now: free the slot and the names.
  if (paused) releaseSlot(host, run, item);
}

export function releaseSlot(host: Host, run: Run, item: QueueItem) {
  host.setBusy(item.id, true);
  const effect = async () => {
    try {
      await host.ports.stages.releaseSlot(item.id);
    } catch (e) {
      host.ports.log({
        kind: "stageError",
        stage: "transcribe",
        message: message(e),
        label: item.displayLabel,
      });
    } finally {
      host.setBusy(item.id, false);
    }
  };
  track(host, run, effect());
}

function startTranscribe(host: Host, run: Run, item: QueueItem) {
  const { id } = item;
  run.transcribing.add(id);
  host.setBusy(id, true);
  host.update(id, (it) => ({
    ...it,
    jobIndex: run.members.get(id),
    transcribe: { status: "running", attempts: it.transcribe.attempts + 1 },
  }));
  const job = jobRef(item, run.members.get(id)!);
  const holding = holdingOf(item);
  const effect = async () => {
    let result: TranscribeResult;
    try {
      if (!holding) throw new Error("Missing acquired artifact / browserPrepared payload");
      result = await host.ports.stages.transcribe(
        job,
        holding,
        jobSettings(run, item),
        () => run.stopTranscription || run.stopped.has(id) || host.removed(id) !== undefined,
      );
    } catch (e) {
      result = { kind: "failed", message: message(e), holding: "kept" };
    }
    const silent = result.kind === "done" && (await heardNothing(host, id, result));
    run.transcribing.delete(id);
    host.setBusy(id, false);
    const gone = host.removed(id);
    if (gone) {
      // A success has released the files itself.
      const kept = result.kind !== "done" && result.holding === "kept";
      await host.drop(gone, kept ? holding : null);
      return;
    }
    transcribed(host, run, id, result, madeBy(jobSettings(run, item), holding));
    if (silent) host.update(id, (it) => ({ ...it, noSpeech: true }));
    // Nothing to make a summary of.
    else if (result.kind === "done" && holding) {
      summarize(host, run, id, !("browser" in holding));
    }
  };
  track(host, run, effect());
}

/** Whether the speech stays on this computer with these settings, and if not,
 * which host hears it. */
function madeBy(settings: AppSettings, holding: Holding | null): Made {
  const online =
    settings.transcriptionMode === "httpApi" &&
    !isLocalAddress(settings.apiBaseUrl) &&
    !(holding && "browser" in holding);
  if (!online) return { madeBy: "local", madeByHost: undefined };
  const { name, host } = serviceLabel(settings.apiBaseUrl);
  return { madeBy: "cloud", madeByHost: host ?? name };
}

type Made = Pick<QueueItem, "madeBy" | "madeByHost">;

function transcribed(
  host: Host,
  run: Run,
  id: string,
  result: TranscribeResult,
  by: Made,
) {
  const item = host.find(id);
  if (!item) return;
  const { attempts } = item.transcribe;

  if (result.kind === "done") {
    // Success released the files: only the Brief video may outlive them (I5).
    host.update(id, ({ artifact: _a, browserPrepared: _b, redo: _r, detectedLanguage: _d, ...it }) => ({
      ...it,
      transcriptPath: result.transcriptPath,
      ...(result.detectedLanguage && it.language === null && {
        detectedLanguage: result.detectedLanguage,
      }),
      // A result found on disk was made some other time, by who knows what.
      ...(it.reused || result.summary.startsWith("Already done")
        ? { madeBy: undefined, madeByHost: undefined }
        : by),
      briefVideo: result.briefVideo ?? null,
      transcribe: { status: "done", attempts, detail: result.summary },
    }));
    return;
  }

  const cancelled = result.kind === "cancelled";
  if (cancelled && run.stopTranscription && result.holding === "kept") run.paused.add(id);
  host.update(id, (it) => {
    const next: QueueItem = {
      ...it,
      transcribe: {
        status: cancelled ? "cancelled" : "error",
        attempts,
        detail: cancelled ? "Cancelled" : result.message,
        failedAt: cancelled ? undefined : Date.now(),
      },
    };
    // The text may be written although the stage failed (Brief FailJob).
    if (result.transcriptPath) next.transcriptPath = result.transcriptPath;
    if (next.browserPrepared && result.browserTracks) {
      next.browserPrepared = { ...next.browserPrepared, tracks: result.browserTracks };
    }
    // Nothing left to retry with: Retry will download again.
    if (result.holding === "missing") {
      delete next.artifact;
      delete next.browserPrepared;
    }
    return next;
  });
  if (result.kind === "failed") {
    host.ports.log({
      kind: "stageError",
      stage: "transcribe",
      message: result.message,
      label: item.displayLabel,
    });
  }
}
