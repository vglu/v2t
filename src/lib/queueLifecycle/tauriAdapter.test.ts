/** Cards 12/13, B6: the Tauri adapter of the two ports, with a fake `invoke`. */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import stageFailure from "../../test-fixtures/stage-failure.json";
import stageWire from "../../types/stage-wire.fixtures.json";
import { transcribeBrowserTracks } from "../browserWhisper";
import { tauriStages, tauriStore } from "./tauriAdapter";
import { artifact, browserPayload, row, settings } from "./testPorts";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("../browserWhisper", () => ({ transcribeBrowserTracks: vi.fn() }));

const job = { id: "a", jobIndex: 2, source: "C:\\a.mp4", sourceKind: "file", displayLabel: "a" } as const;
const commands = () => invoke.mock.calls.map((call) => call[0]);
const running = () => false;

beforeEach(() => {
  invoke.mockReset();
  vi.mocked(transcribeBrowserTracks).mockReset();
});

describe("acquire", () => {
  it("passes the artifact on without the wire tag", async () => {
    invoke.mockResolvedValue({ kind: "ready", ...artifact("a"), videoForBrief: "C:\\v.mp4" });

    expect(await tauriStages.acquire(job, settings)).toEqual({
      kind: "ready",
      artifact: { ...artifact("a"), videoForBrief: "C:\\v.mp4" },
    });
  });

  it("wraps browser audio and passes a finished text through", async () => {
    invoke.mockResolvedValueOnce({ kind: "browserPrepared", ...browserPayload("a") });
    expect(await tauriStages.acquire(job, settings)).toEqual({
      kind: "browserPrepared",
      payload: browserPayload("a"),
    });
    const completed = { kind: "completed", transcriptPath: "C:\\a.txt", summary: "Subs" };
    invoke.mockResolvedValueOnce(completed);
    expect(await tauriStages.acquire(job, settings)).toEqual(completed);
  });

  it("tells a cancellation from a failure", async () => {
    invoke.mockRejectedValueOnce("Job cancelled");
    expect(await tauriStages.acquire(job, settings)).toEqual({ kind: "cancelled" });
    invoke.mockRejectedValueOnce("HTTP 404");
    expect(await tauriStages.acquire(job, settings)).toEqual({ kind: "failed", message: "HTTP 404" });
  });
});

describe("the envelopes Rust records", () => {
  it("decodes every kind and hands the artifact back whole", async () => {
    invoke.mockResolvedValueOnce(stageWire.ready);
    const acquired = await tauriStages.acquire(job, settings);
    if (acquired.kind !== "ready") throw new Error(acquired.kind);
    // @ts-expect-error TypeScript reads only workDir, bytesOnDisk and videoForBrief.
    void acquired.artifact.wavPaths;

    invoke.mockRejectedValueOnce(stageWire.stageFailure);
    const failed = await tauriStages.transcribe(job, { artifact: acquired.artifact }, settings, running);
    const { kind: _, ...sent } = stageWire.ready;
    expect((invoke.mock.calls[1][1] as { artifact: unknown }).artifact).toEqual(sent);
    expect(failed).toMatchObject({ kind: "failed", holding: "kept", transcriptPath: "C:\\Out\\a.txt" });

    invoke.mockResolvedValueOnce(stageWire.completed);
    expect(await tauriStages.acquire(job, settings)).toEqual(stageWire.completed);
    invoke.mockResolvedValueOnce(stageWire.browserPrepared);
    const { kind, ...payload } = stageWire.browserPrepared;
    expect(await tauriStages.acquire(job, settings)).toEqual({ kind, payload });
  });
});

describe("transcribe an artifact", () => {
  const holding = { artifact: artifact("a") };
  const transcribe = () => tauriStages.transcribe(job, holding, settings, running);

  it("returns the text and the surviving Brief video", async () => {
    invoke.mockResolvedValue({ transcriptPath: "C:\\a.txt", summary: "Saved", briefVideo: "C:\\v.mp4" });

    expect(await transcribe()).toEqual({
      kind: "done",
      transcriptPath: "C:\\a.txt",
      summary: "Saved",
      briefVideo: "C:\\v.mp4",
    });
    expect(invoke.mock.calls[0][1]).toMatchObject({ artifact: holding.artifact });
  });

  it("reads the stage failure Rust serializes", async () => {
    invoke.mockRejectedValueOnce(stageFailure);
    expect(await transcribe()).toEqual({
      kind: "failed",
      message: stageFailure.message,
      transcriptPath: stageFailure.transcriptPath,
      holding: stageFailure.artifact,
    });
    invoke.mockRejectedValueOnce({ ...stageFailure, cancelled: true, artifact: "missing" });
    expect(await transcribe()).toMatchObject({ kind: "cancelled", holding: "missing" });
    invoke.mockRejectedValueOnce("bridge down");
    expect(await transcribe()).toEqual({ kind: "failed", message: "bridge down", holding: "kept" });
  });
});

describe("transcribe browser audio", () => {
  const holding = { browser: browserPayload("a") };
  const replanned = [{ wavPath: "a.wav", transcriptPath: "b.txt", skipTranscribe: true }];
  const answers: Record<string, unknown> = {
    begin_browser_queue_job: replanned,
    browser_queue_job_finish: { transcriptPath: "C:\\b.txt", summary: "Saved" },
  };
  beforeEach(() => invoke.mockImplementation(async (command: string) => answers[command]));

  it("begins, transcribes and finishes", async () => {
    vi.mocked(transcribeBrowserTracks).mockResolvedValue([]);

    expect(await tauriStages.transcribe(job, holding, settings, running)).toEqual({
      kind: "done",
      transcriptPath: "C:\\b.txt",
      summary: "Saved",
    });
    expect(commands()).toEqual(["begin_browser_queue_job", "browser_queue_job_finish"]);
    expect(vi.mocked(transcribeBrowserTracks).mock.calls[0][0].tracks).toEqual(replanned);
  });

  it("stopped after recognition: releases the slot and does not finish", async () => {
    let stopped = false;
    vi.mocked(transcribeBrowserTracks).mockImplementation(async () => {
      stopped = true;
      return [];
    });

    expect(await tauriStages.transcribe(job, holding, settings, () => stopped)).toEqual({
      kind: "cancelled",
      holding: "kept",
      browserTracks: replanned,
    });
    expect(commands()).toEqual(["begin_browser_queue_job", "release_queue_job_slot"]);
  });

  it("a failure releases the slot once and keeps the files", async () => {
    vi.mocked(transcribeBrowserTracks).mockRejectedValue(new Error("WASM died"));

    expect(await tauriStages.transcribe(job, holding, settings, running)).toMatchObject({
      kind: "failed",
      message: "WASM died",
      holding: "kept",
    });
    expect(commands()).toEqual(["begin_browser_queue_job", "release_queue_job_slot"]);
  });
});

describe("cancel and release", () => {
  it("names the cancel slot by scope", async () => {
    await tauriStages.cancel("a", "item");
    await tauriStages.cancel("a", "brief");
    expect(invoke.mock.calls.map((c) => c[1])).toEqual([{ jobId: "a" }, { jobId: "a:brief" }]);
  });

  it("releases each kind of holding and does not swallow the failure", async () => {
    await tauriStages.release("a", { artifact: artifact("a") });
    await tauriStages.release("a", { browser: browserPayload("a") });
    expect(commands()).toEqual(["discard_artifact", "discard_temp_work_dir"]);
    invoke.mockRejectedValueOnce("busy");
    await expect(tauriStages.release("a", { artifact: artifact("a") })).rejects.toBe("busy");
  });
});

describe("store", () => {
  afterEach(() => {
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
  });
  const inTauri = () => {
    (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {};
  };

  it("loads rows, disk facts and the unread count", async () => {
    const state = { items: [row("a")], disk: {} };
    invoke.mockImplementation(async (command: string) =>
      command === "load_ui_queue_state" ? state : 3,
    );

    expect(await tauriStore.load()).toEqual({ status: "loaded", ...state, unreadRows: 3 });
  });

  it("a failed read is a failure inside Tauri and unavailable outside", async () => {
    invoke.mockRejectedValue("locked");
    expect(await tauriStore.load()).toEqual({ status: "unavailable" });
    inTauri();
    expect(await tauriStore.load()).toEqual({ status: "failed", error: "locked" });
  });

  it("a failed save rejects inside Tauri only", async () => {
    invoke.mockRejectedValue("locked");
    await expect(tauriStore.save([])).resolves.toBeUndefined();
    inTauri();
    await expect(tauriStore.save([])).rejects.toThrow("locked");
  });
});
