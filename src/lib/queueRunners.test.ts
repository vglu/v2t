/**
 * Card 60: what the runner loops promise to the panel. The loops are the real
 * ones; only the Tauri calls are controllable fakes.
 */
import { describe, expect, it, vi } from "vitest";
import { defaultAppSettings } from "../types/settings";
import type { AcquireOutcome, ProcessQueueItemResult } from "../types/job";
import type { QueueItem } from "../types/queue";
import {
  PendingArtifactsBackpressure,
  runAcquireLoop,
  runTranscribeLoop,
  type QueueRunnersInvoke,
} from "./queueRunners";

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((res) => {
    resolve = res;
  });
  return { promise, resolve };
}

const tick = () => new Promise((r) => setTimeout(r, 10));

const settings = {
  ...defaultAppSettings,
  outputDir: "C:\\Out",
  acquireConcurrency: 2,
  transcribeConcurrency: 2,
  maxPendingArtifacts: 4,
};

function item(id: string): QueueItem {
  return {
    id,
    kind: "url",
    source: `https://example.com/${id}`,
    displayLabel: id,
    language: null,
    acquire: { status: "pending", attempts: 0 },
    transcribe: { status: "pending", attempts: 0 },
  };
}

function readyItem(id: string): QueueItem {
  const it = item(id);
  it.acquire.status = "done";
  it.artifact = {
    workDir: `C:\\Temp\\v2t-work-${id}`,
    wavPaths: ["a.wav"],
    sourceMediaFiles: [],
    sourceMediaFilesAreAudio: false,
    date: "2026-12-03",
    displayLabel: id,
    nTracks: 1,
    bytesOnDisk: 4,
  };
  return it;
}

const completed: AcquireOutcome = {
  kind: "completed",
  transcriptPath: "C:\\Out\\a.txt",
  summary: "Saved",
};

const prepared: AcquireOutcome = {
  kind: "browserPrepared",
  tracks: [{ wavPath: "a.wav", transcriptPath: "a.txt", skipTranscribe: false }],
  workDir: "C:\\Temp\\v2t-work-b",
  deleteAudioAfter: true,
  language: null,
  whisperModelId: "base",
  exportWebVtt: false,
};

function fakeInvoke(overrides: Partial<QueueRunnersInvoke>): QueueRunnersInvoke {
  const unexpected = () => Promise.reject(new Error("unexpected call"));
  return {
    acquireMediaItem: unexpected,
    transcribeArtifact: unexpected,
    browserQueueJobFinish: unexpected,
    beginBrowserQueueJob: unexpected,
    releaseQueueJobSlot: () => Promise.resolve(),
    discardTempWorkDir: () => Promise.resolve(),
    ...overrides,
  };
}

function watch(work: Promise<void>) {
  const state = { returned: false };
  void work.then(() => {
    state.returned = true;
  });
  return state;
}

describe("a runner returns only when every call it started has settled", () => {
  it("acquire: whatever the row says meanwhile", async () => {
    const calls = [deferred<AcquireOutcome>(), deferred<AcquireOutcome>()];
    let started = 0;
    const items = [item("a"), item("b")];
    const run = watch(
      runAcquireLoop({
        items,
        jobIndexItems: items,
        settings,
        invoke: fakeInvoke({ acquireMediaItem: () => calls[started++].promise }),
        shouldStop: () => false,
        isTranscriptionStopped: () => false,
        backpressure: PendingArtifactsBackpressure.fromSettings(settings, items),
        onUpdate: () => {},
      }),
    );
    await tick();
    items[0].acquire.status = "cancelled";
    calls[1].resolve(completed);
    await tick();

    expect(run.returned).toBe(false);
    calls[0].resolve(completed);
    await tick();
    expect(run.returned).toBe(true);
  });

  it("transcribe: whatever the row says meanwhile", async () => {
    const calls = [deferred<ProcessQueueItemResult>(), deferred<ProcessQueueItemResult>()];
    let started = 0;
    const items = [readyItem("a"), readyItem("b")];
    const run = watch(
      runTranscribeLoop({
        items,
        jobIndexItems: items,
        settings,
        invoke: fakeInvoke({ transcribeArtifact: () => calls[started++].promise }),
        shouldStop: () => false,
        backpressure: PendingArtifactsBackpressure.fromSettings(settings, items),
        onUpdate: () => {},
      }),
    );
    await tick();
    items[0].transcribe.status = "cancelled";
    calls[1].resolve({ transcriptPath: "b.txt", summary: "Saved" });
    await tick();

    expect(run.returned).toBe(false);
    calls[0].resolve({ transcriptPath: "a.txt", summary: "Saved" });
    await tick();
    expect(run.returned).toBe(true);
  });

  // The interleaving from the review of card 60: Stop while one acquire answers
  // browserPrepared and the other completes.
  it("a stopped run does not return while a browser slot is being released", async () => {
    const calls = [deferred<AcquireOutcome>(), deferred<AcquireOutcome>()];
    const release = deferred<void>();
    const releaseSlot = vi.fn(() => release.promise);
    let started = 0;
    let stop = false;
    const items = [item("a"), item("b")];
    const run = watch(
      runAcquireLoop({
        items,
        jobIndexItems: items,
        settings,
        invoke: fakeInvoke({
          acquireMediaItem: () => calls[started++].promise,
          releaseQueueJobSlot: releaseSlot,
        }),
        shouldStop: () => stop,
        isTranscriptionStopped: () => stop,
        backpressure: PendingArtifactsBackpressure.fromSettings(settings, items),
        onUpdate: () => {},
      }),
    );
    await tick();
    stop = true;
    calls[0].resolve(prepared);
    await tick();
    calls[1].resolve(completed);
    await tick();

    expect(releaseSlot).toHaveBeenCalledWith("a");
    expect(run.returned).toBe(false);
    release.resolve();
    await tick();
    expect(run.returned).toBe(true);
    // Neither result is thrown away.
    expect(items.map((it) => [it.acquire.status, it.transcribe.status])).toEqual([
      ["done", "cancelled"],
      ["done", "done"],
    ]);
    expect(items[0].browserPrepared?.workDir).toBe("C:\\Temp\\v2t-work-b");
  });
});

describe("a result that arrives after Stop is kept", () => {
  async function acquireOne(stop: { downloads: boolean; transcription: boolean }) {
    const call = deferred<AcquireOutcome>();
    const releaseSlot = vi.fn(() => Promise.resolve());
    const stopped = { downloads: false, transcription: false };
    const items = [item("a")];
    const run = runAcquireLoop({
      items,
      jobIndexItems: items,
      settings,
      invoke: fakeInvoke({
        acquireMediaItem: () => call.promise,
        releaseQueueJobSlot: releaseSlot,
      }),
      shouldStop: () => stopped.downloads,
      isTranscriptionStopped: () => stopped.transcription,
      backpressure: PendingArtifactsBackpressure.fromSettings(settings, items),
      onUpdate: () => {},
    });
    await tick();
    Object.assign(stopped, stop);
    call.resolve(prepared);
    await run;
    return { row: items[0], releaseSlot };
  }

  it("browser audio waits for transcription when only downloads stopped", async () => {
    const { row, releaseSlot } = await acquireOne({ downloads: true, transcription: false });
    expect([row.acquire.status, row.transcribe.status]).toEqual(["done", "pending"]);
    expect(releaseSlot).not.toHaveBeenCalled();
  });

  it.each([true, false])(
    "browser audio is paused and its slot released when transcription stopped (downloads %s)",
    async (downloads) => {
      const { row, releaseSlot } = await acquireOne({ downloads, transcription: true });
      expect([row.acquire.status, row.transcribe.status]).toEqual(["done", "cancelled"]);
      expect(row.browserPrepared).toBeDefined();
      expect(releaseSlot).toHaveBeenCalledWith("a");
    },
  );
});
