/** Cards 12/13, B4: Stop, Retry and the repeat of Brief, races of 51/59/60 included. */
import { describe, expect, it } from "vitest";
import { artifact, browserPayload, harness, row, settings, tick } from "./testPorts";

const all = { canDownloadUrls: true };
const capped = { ...settings, maxPendingArtifacts: 1 };
const ready = (id: string) => row(id, "done", "pending", { artifact: artifact(id) });
const prepared = (id: string) =>
  row(id, "done", "pending", { browserPrepared: browserPayload(id) });
const saved = { kind: "done", transcriptPath: "C:\\Out\\a.txt", summary: "Saved" } as const;
const completed = { kind: "completed", transcriptPath: "C:\\Out\\a.txt", summary: "Subs" } as const;
const cancelled = { kind: "cancelled", holding: "kept" } as const;

/** A promise that reports whether it has settled. */
function watch(promise: Promise<unknown>) {
  const state = { settled: false };
  void promise.then(() => {
    state.settled = true;
  });
  return state;
}

describe("stop", () => {
  it("downloads: cancels the running one and the pending ones, transcription goes on", async () => {
    const h = harness();
    await h.seed(ready("a"), row("b"), row("c"));
    void h.queue.start({ ...settings, acquireConcurrency: 1 }, all);
    await tick();

    h.queue.stop("downloads");

    expect(h.cancel).toMatchObject([{ itemId: "b", scope: "acquire" }]);
    expect(h.item("c").acquire.status).toBe("cancelled");
    expect(h.item("a").transcribe.status).toBe("running");
    expect(h.transcribe[0].stopped()).toBe(false);
    h.acquire[0].resolve({ kind: "cancelled" });
    await tick();
    expect(h.item("b").acquire.status).toBe("cancelled");
  });

  it("transcription keeps files; retry transcribes without acquire", async () => {
    const h = harness();
    await h.seed(ready("a"), ready("b"));
    const run = h.queue.start({ ...settings, transcribeConcurrency: 1 }, all);
    await tick();

    h.queue.stop("transcription");
    expect(h.cancel).toMatchObject([{ itemId: "a", scope: "transcribe" }]);
    expect(h.transcribe[0].stopped()).toBe(true);
    h.transcribe[0].resolve(cancelled);
    await run;

    expect(h.items().map((it) => it.transcribe.status)).toEqual(["cancelled", "cancelled"]);
    expect(h.items().every((it) => it.artifact)).toBe(true);
    expect(h.release).toHaveLength(0);

    expect(await h.queue.retry("b", "transcribe")).toEqual({ ok: true });
    void h.queue.start(settings, all);
    await tick();
    expect(h.transcribe[1].job.id).toBe("b");
    expect(h.acquire).toHaveLength(0);
  });

  it("all: cancels the whole job of a running row and releases waiting browser slots", async () => {
    const h = harness();
    await h.seed(row("a"), prepared("b"));
    const run = h.queue.start({ ...settings, transcribeConcurrency: 0 }, all);
    await tick();

    h.queue.stop("all");
    expect(h.cancel).toMatchObject([{ itemId: "a", scope: "item" }]);
    expect(h.releaseSlot.map((c) => c.itemId)).toEqual(["b"]);
    h.acquire[0].resolve({ kind: "cancelled" });
    await run;

    expect(h.item("b")).toMatchObject({ transcribe: { status: "cancelled" } });
    expect(h.item("b").browserPrepared).toBeDefined();
    expect(h.release).toHaveLength(0);
  });

  it.each(["downloads", "all"] as const)("%s ends a run whose download is held", async (scope) => {
    const h = harness();
    await h.seed(ready("a"), row("b"));
    const run = h.queue.start(capped, all);
    await tick();

    h.queue.stop(scope);
    expect(h.item("b").acquire.status).toBe("cancelled");
    h.transcribe[0].resolve(saved);
    await run;
    expect(h.acquire).toHaveLength(0);
  });

  it("stop transcription with full cap ends the run, and the next Start takes the row", async () => {
    const h = harness();
    await h.seed(ready("a"), row("b"));
    const run = h.queue.start(capped, all);
    await tick();

    h.queue.stop("transcription");
    h.transcribe[0].resolve(cancelled);
    await run;
    expect(h.item("b").acquire.status).toBe("waiting");

    void h.queue.start(capped, all);
    await tick();
    expect(h.acquire.map((c) => c.job.id)).toEqual(["b"]);
  });

  it("ready that arrives after Stop all is kept as Paused", async () => {
    const h = harness();
    await h.seed(row("a"), row("b"));
    const run = h.queue.start(settings, all);
    await tick();

    h.queue.stop("all");
    h.acquire[0].resolve({ kind: "ready", artifact: artifact("a") });
    h.acquire[1].resolve(completed);
    await run;

    expect(h.item("a")).toMatchObject({
      acquire: { status: "done" },
      transcribe: { status: "cancelled" },
      artifact: artifact("a"),
    });
    expect(h.item("b").transcribe.status).toBe("done");
  });

  it("browser audio that arrives after Stop transcription releases its slot", async () => {
    const h = harness();
    await h.seed(row("a"));
    const run = h.queue.start(settings, all);
    await tick();
    h.auto.releaseSlot = false;

    h.queue.stop("transcription");
    h.acquire[0].resolve({ kind: "browserPrepared", payload: browserPayload("a") });
    const state = watch(run);
    await tick();

    expect(h.releaseSlot.map((c) => c.itemId)).toEqual(["a"]);
    // The run does not end while the release is pending (I3).
    expect(state.settled).toBe(false);
    expect(await h.queue.retry("a", "transcribe")).toEqual({ ok: false, reason: "running" });
    h.releaseSlot[0].resolve();
    await run;
  });

  it("start does not resolve and retry is refused until the cancel settled", async () => {
    const h = harness();
    await h.seed(ready("a"));
    const run = h.queue.start(settings, all);
    await tick();
    h.auto.cancel = false;
    const state = watch(run);

    h.queue.stop("transcription");
    h.transcribe[0].resolve(cancelled);
    await tick();
    expect(state.settled).toBe(false);
    expect(await h.queue.retry("a", "transcribe")).toEqual({ ok: false, reason: "running" });

    h.cancel[0].resolve();
    await run;
    expect(await h.queue.retry("a", "transcribe")).toEqual({ ok: true });
  });
});

describe("retry", () => {
  const failed = () =>
    row("a", "done", "error", {
      artifact: artifact("a"),
      transcriptPath: "C:\\Out\\a.txt",
      subtasks: [{ id: "s", index: 1, title: "t", originalUrl: "u", status: "done" }],
    });

  it.each(["cancelled", "error"] as const)("a %s row with files becomes Ready", async (status) => {
    const h = harness();
    await h.seed({ ...failed(), transcribe: { status, attempts: 1, detail: "x" } });

    expect(await h.queue.retry("a", "transcribe")).toEqual({ ok: true });

    expect(h.item("a")).toMatchObject({
      transcribe: { status: "pending" },
      transcriptPath: null,
      subtasks: [{ status: "pending" }],
      artifact: artifact("a"),
    });
    expect(h.release).toHaveLength(0);
  });

  it("without files, retry of the transcription downloads again", async () => {
    const h = harness();
    await h.seed(row("a", "done", "error"));

    await h.queue.retry("a", "transcribe");

    expect(h.item("a").acquire).toMatchObject({ status: "pending", attempts: 0 });
  });

  it("retry download releases the files, and only then resets the row", async () => {
    const h = harness();
    h.auto.release = false;
    await h.seed({ ...failed(), briefVideo: "C:\\v.mp4" });

    const retried = h.queue.retry("a", "acquire");
    await tick();
    expect(await h.queue.start(settings, all)).toEqual({ ok: false, reason: "busy" });
    expect(await h.queue.retry("a", "acquire")).toEqual({ ok: false, reason: "busy" });
    h.release[0].resolve();

    expect(await retried).toEqual({ ok: true });
    expect(h.item("a")).toMatchObject({
      acquire: { status: "pending" },
      transcribe: { status: "pending" },
      transcriptPath: null,
      briefVideo: null,
    });
    expect(h.item("a").artifact).toBeUndefined();
  });

  it("a failed release leaves the row as it was", async () => {
    const h = harness();
    h.auto.release = false;
    await h.seed(failed());
    const before = h.item("a");

    const retried = h.queue.retry("a", "acquire");
    await tick();
    h.release[0].reject(new Error("file is busy"));

    expect(await retried).toEqual({ ok: false, reason: "releaseFailed" });
    expect(h.item("a")).toEqual(before);
    expect(h.log).toContainEqual({ kind: "releaseError", message: "file is busy", label: "a" });
  });

  it("is refused when the row was removed while its files were being released", async () => {
    const h = harness();
    await h.seed(row("a", "done", "done"));

    const retried = h.queue.retry("a", "acquire");
    h.queue.clearDone();

    expect(await retried).toEqual({ ok: false, reason: "notAllowed" });
    expect(h.items()).toEqual([]);
  });

  it("is refused for an unsupported row", async () => {
    const h = harness();
    await h.seed(row("a", "unsupported", "cancelled"));

    expect(await h.queue.retry("a", "acquire")).toEqual({ ok: false, reason: "notAllowed" });
  });
});

describe("repeat of Brief", () => {
  const finished = () =>
    row("a", "done", "done", { transcriptPath: "C:\\Out\\a.txt", briefVideo: "C:\\v.mp4" });

  it("reads the text and the surviving video, once at a time", async () => {
    const h = harness();
    await h.seed(finished());

    const brief = h.queue.retryBrief("a", settings);
    expect(h.queue.getSnapshot().briefItemIds.has("a")).toBe(true);
    expect(await h.queue.retryBrief("a", settings)).toEqual({ ok: false, reason: "busy" });
    expect(h.brief[0]).toMatchObject({ transcriptPath: "C:\\Out\\a.txt", video: "C:\\v.mp4" });
    h.brief[0].resolve("C:\\Out\\a.pdf");

    expect(await brief).toEqual({ ok: true });
    expect(h.queue.getSnapshot().briefItemIds.size).toBe(0);
    expect(h.log).toContainEqual({ kind: "briefSaved", label: "a", path: "C:\\Out\\a.pdf" });
  });

  it.each([
    ["cancelBrief", (h: ReturnType<typeof harness>) => h.queue.cancelBrief("a")],
    ["stop all", (h: ReturnType<typeof harness>) => h.queue.stop("all")],
  ])("%s cancels it and the row stays Done", async (_name, press) => {
    const h = harness();
    await h.seed(finished());
    const brief = h.queue.retryBrief("a", settings);

    press(h);
    h.brief[0].reject(new Error("Job cancelled"));
    await brief;

    expect(h.cancel).toMatchObject([{ itemId: "a", scope: "brief" }]);
    expect(h.log).toContainEqual({ kind: "briefCancelled", label: "a" });
    expect(h.item("a").transcribe.status).toBe("done");
  });
});
