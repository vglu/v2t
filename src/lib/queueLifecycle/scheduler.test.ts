/** Cards 12/13, B3: what a run starts, in which order, and what results do. */
import { describe, expect, it } from "vitest";
import { artifact, browserPayload, harness, row, settings, tick } from "./testPorts";

const all = { canDownloadUrls: true };
const ready = (id: string, bytes = 4) =>
  row(id, "done", "pending", { artifact: artifact(id, bytes) });
const saved = { kind: "done", transcriptPath: "C:\\Out\\a.txt", summary: "Saved" } as const;
const completed = { kind: "completed", transcriptPath: "C:\\Out\\a.txt", summary: "Subs" } as const;

describe("start", () => {
  it("transcribes a restored Ready item without acquiring", async () => {
    const h = harness();
    await h.seed(ready("a"));

    const run = h.queue.start(settings, all);
    await tick();
    expect(h.queue.getSnapshot().running).toBe(true);
    expect(h.acquire).toHaveLength(0);
    h.transcribe[0].resolve(saved);

    expect(await run).toEqual({ ok: true });
    expect(h.queue.getSnapshot().running).toBe(false);
  });

  it("is refused before the load, without work, and while running", async () => {
    const h = harness();
    expect(await h.queue.start(settings, all)).toEqual({ ok: false, reason: "notLoaded" });
    await h.seed(row("a", "done", "done"));
    expect(await h.queue.start(settings, all)).toEqual({ ok: false, reason: "nothingToRun" });

    h.queue.add([{ kind: "file", source: "C:\\a.mp4", displayLabel: "a" }], null);
    void h.queue.start(settings, all);
    expect(await h.queue.start(settings, all)).toEqual({ ok: false, reason: "running" });
  });

  it("leaves links alone when they cannot be downloaded", async () => {
    const h = harness();
    await h.seed(row("url"), row("file", "pending", "pending", { kind: "file" }));

    void h.queue.start(settings, { canDownloadUrls: false });
    await tick();

    expect(h.acquire.map((c) => c.job)).toMatchObject([
      { id: "file", jobIndex: 2, sourceKind: "file" },
    ]);
  });

  it("items added during a run survive and are not part of it", async () => {
    const h = harness();
    await h.seed(row("a"));
    const run = h.queue.start(settings, all);
    await tick();

    h.queue.add([{ kind: "file", source: "C:\\late.mp4", displayLabel: "late" }], null);
    h.acquire[0].resolve(completed);
    await run;

    expect(h.acquire).toHaveLength(1);
    expect(h.items().map((it) => it.acquire.status)).toEqual(["done", "pending"]);
  });

  it("refuses language change and Clear all while a row is running", async () => {
    const h = harness();
    await h.seed(row("a"));
    void h.queue.start(settings, all);
    await tick();

    expect(h.queue.getSnapshot().busyItemIds.has("a")).toBe(true);
    expect(h.queue.setLanguage("a", "de")).toEqual({ ok: false, reason: "notAllowed" });
    expect(await h.queue.clearAll({ confirmed: true })).toEqual({ ok: false, reason: "running" });
  });
});

describe("job index", () => {
  it("is not handed to a new row while a retried row still holds it", async () => {
    const h = harness();
    await h.seed(row("a"), row("b"));
    const first = h.queue.start(settings, all);
    await tick();
    h.acquire[0].resolve(completed);
    h.acquire[1].resolve({ kind: "failed", message: "boom" });
    await first;

    h.queue.clearDone();
    h.queue.add([{ kind: "file", source: "C:\\c.mp4", displayLabel: "c" }], null);
    await h.queue.retry("b", "acquire");
    void h.queue.start(settings, all);
    await tick();

    expect(h.acquire.slice(2).map((c) => [c.job.id, c.job.jobIndex])).toEqual([
      ["b", 2],
      ["id1", 1],
    ]);
    expect(h.items().map((it) => it.jobIndex)).toEqual([2, 1]);
  });

  it("of a repeated Brief is the row's own, not its current place", async () => {
    const h = harness();
    await h.seed(row("a", "done", "done", { jobIndex: 7, transcriptPath: "C:\\Out\\a.txt" }));

    void h.queue.retryBrief("a", settings);

    expect(h.brief[0].job.jobIndex).toBe(7);
  });
});

describe("pending artifacts cap", () => {
  const capped = { ...settings, maxPendingArtifacts: 1 };

  it("restored Ready items count: the download waits until one is transcribed", async () => {
    const h = harness();
    await h.seed(ready("a"), row("b"));
    const run = h.queue.start(capped, all);
    await tick();

    expect(h.item("b").acquire).toMatchObject({ status: "waiting", detail: "transcription is behind" });
    expect(h.acquire).toHaveLength(0);
    h.transcribe[0].resolve(saved);
    await tick();

    expect(h.item("b").acquire.status).toBe("running");
    h.acquire[0].resolve(completed);
    await run;
  });

  it("running downloads take a place", async () => {
    const h = harness();
    await h.seed(row("a"), row("b"));
    void h.queue.start(capped, all);
    await tick();

    expect(h.acquire).toHaveLength(1);
    expect(h.item("b").acquire.status).toBe("waiting");
  });

  it("limits the bytes of the held artifacts", async () => {
    const h = harness();
    await h.seed(ready("a", 2 * 1024 * 1024), row("b"));
    void h.queue.start({ ...settings, maxPendingArtifactsMb: 1 }, all);
    await tick();

    expect(h.acquire).toHaveLength(0);
  });

  it("a failed transcription frees its place", async () => {
    const h = harness();
    await h.seed(ready("a"), row("b"));
    void h.queue.start(capped, all);
    await tick();

    h.transcribe[0].resolve({ kind: "failed", message: "boom", holding: "kept" });
    await tick();

    expect(h.acquire).toHaveLength(1);
  });
});

describe("stage results", () => {
  it("success drops the holding and keeps the surviving Brief video", async () => {
    const h = harness();
    await h.seed(row("a"));
    const run = h.queue.start(settings, all);
    await tick();
    h.acquire[0].resolve({ kind: "ready", artifact: { ...artifact("a"), extra: 1 } as never });
    await tick();
    // The artifact passes through unchanged (I10).
    expect(h.transcribe[0].holding).toMatchObject({ artifact: { extra: 1 } });
    h.transcribe[0].resolve({ ...saved, briefVideo: "C:\\v.mp4" });
    await run;

    expect(h.item("a")).toMatchObject({
      acquire: { status: "done", attempts: 1 },
      transcribe: { status: "done", detail: "Saved", attempts: 1 },
      transcriptPath: "C:\\Out\\a.txt",
      briefVideo: "C:\\v.mp4",
    });
    expect(h.item("a").artifact).toBeUndefined();
    expect(h.release).toHaveLength(0);
  });

  it("browser audio is transcribed from its payload and dropped on success", async () => {
    const h = harness();
    await h.seed(row("a"));
    const run = h.queue.start(settings, all);
    await tick();
    h.acquire[0].resolve({ kind: "browserPrepared", payload: browserPayload("a") });
    await tick();
    expect(h.transcribe[0].holding).toEqual({ browser: browserPayload("a") });
    h.transcribe[0].resolve(saved);
    await run;

    expect(h.item("a").browserPrepared).toBeUndefined();
  });

  it.each(["artifact", "browser"] as const)(
    "language changed after download is used by transcribe (%s)",
    async (kind) => {
      const h = harness();
      await h.seed(row("a"));
      void h.queue.start({ ...settings, transcribeConcurrency: 0 }, all);
      await tick();
      h.acquire[0].resolve(
        kind === "artifact"
          ? { kind: "ready", artifact: artifact("a") }
          : { kind: "browserPrepared", payload: browserPayload("a") },
      );
      await tick();
      h.queue.setLanguage("a", "de");
      void h.queue.start(settings, all);
      await tick();

      expect(h.transcribe[0].language).toBe("de");
    },
  );

  it("a failure keeps the files and the transcript path; missing files are forgotten", async () => {
    const h = harness();
    await h.seed(ready("kept"), ready("gone"));
    const run = h.queue.start(settings, all);
    await tick();
    h.transcribe[0].resolve({
      kind: "failed",
      message: "Brief failed",
      holding: "kept",
      transcriptPath: "C:\\Out\\kept.txt",
    });
    h.transcribe[1].resolve({ kind: "failed", message: "no files", holding: "missing" });
    await run;

    expect(h.item("kept")).toMatchObject({
      transcribe: { status: "error", detail: "Brief failed" },
      transcriptPath: "C:\\Out\\kept.txt",
    });
    expect(h.item("kept").artifact).toBeDefined();
    expect(h.item("gone").artifact).toBeUndefined();
    expect(h.log).toContainEqual({ kind: "stageError", stage: "transcribe", message: "no files", label: "gone" });
  });

  it("acquire failure and a thrown error end on the row", async () => {
    const h = harness();
    await h.seed(row("a"), row("b"));
    const run = h.queue.start(settings, all);
    await tick();
    h.acquire[0].resolve({ kind: "failed", message: "HTTP 404" });
    h.acquire[1].reject(new Error("bridge down"));
    await run;

    expect(h.items().map((it) => it.acquire)).toMatchObject([
      { status: "error", detail: "HTTP 404" },
      { status: "error", detail: "bridge down" },
    ]);
  });
});
