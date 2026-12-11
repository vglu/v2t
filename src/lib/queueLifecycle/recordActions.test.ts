/** Card 90: actions on one record, through the interface of the queue. */
import { describe, expect, it } from "vitest";
import { recordTitle } from "./queue";
import { artifact, harness, row, settings, tick } from "./testPorts";

const options = { canDownloadUrls: true };

describe("remove one record", () => {
  it("cancels the running work first; a late answer does not bring the row back", async () => {
    const h = harness();
    await h.seed(row("a"), row("b"));
    void h.queue.start(settings, options);
    await tick();

    expect(await h.queue.remove("a")).toEqual({ ok: true });
    expect(h.cancel.map((c) => [c.itemId, c.scope])).toEqual([["a", "item"]]);
    expect(h.items().map((it) => it.id)).toEqual(["b"]);

    h.acquire[0].resolve({ kind: "ready", artifact: artifact("a") });
    await tick();
    expect(h.items().map((it) => it.id)).toEqual(["b"]);
    expect(h.transcribe).toHaveLength(0);
    // The files the late answer brought are freed.
    expect(h.release.map((r) => r.itemId)).toEqual(["a"]);
  });

  it("frees the files of a transcription only after it has ended", async () => {
    const h = harness();
    await h.seed(row("a", "done", "pending", { artifact: artifact("a") }));
    void h.queue.start(settings, options);
    await tick();

    await h.queue.remove("a");
    expect(h.release).toHaveLength(0);

    h.transcribe[0].resolve({ kind: "cancelled", holding: "kept" });
    await tick();
    expect(h.release.map((r) => r.itemId)).toEqual(["a"]);
    expect(h.items()).toEqual([]);
    expect(h.queue.getSnapshot().running).toBe(false);
  });

  it("leaves the result files of a finished record alone", async () => {
    const h = harness();
    await h.seed(row("a", "done", "done", { transcriptPath: "C:\\Out\\a.txt" }));

    expect(await h.queue.remove("a")).toEqual({ ok: true });
    expect(h.items()).toEqual([]);
    expect(h.release).toHaveLength(0);
  });

  it("frees the temporary files of a stopped record", async () => {
    const h = harness();
    await h.seed(row("a", "done", "cancelled", { artifact: artifact("a") }));

    await h.queue.remove("a");
    expect(h.release.map((r) => r.itemId)).toEqual(["a"]);
  });
});

describe("continue a stopped record", () => {
  it("after a restart transcribes without downloading again, and only that record", async () => {
    const h = harness();
    await h.seed(
      row("a", "done", "cancelled", { artifact: artifact("a") }),
      row("b"),
    );

    expect(h.queue.resume("a")).toEqual({ ok: true });
    void h.queue.start(settings, { ...options, only: ["a"] });
    await tick();

    expect(h.acquire).toHaveLength(0);
    expect(h.transcribe.map((c) => c.job.id)).toEqual(["a"]);
    expect(h.item("b").acquire.status).toBe("pending");
  });

  it("downloads again only what was stopped before it was downloaded", async () => {
    const h = harness();
    await h.seed(row("a", "cancelled", "pending"));

    h.queue.resume("a");
    expect(h.item("a").acquire.status).toBe("pending");
  });

  it("is refused for a record that is not stopped", async () => {
    const h = harness();
    await h.seed(row("a"));
    expect(h.queue.resume("a")).toEqual({ ok: false, reason: "notAllowed" });
  });
});

describe("the same input again", () => {
  const source = "https://example.com/a";
  const incoming = { kind: "url" as const, source, displayLabel: "a" };

  it("names the finished record instead of adding a second one", async () => {
    const h = harness();
    await h.seed(row("a", "done", "done", { transcriptPath: "C:\\Out\\a.txt" }));

    expect(h.queue.add([incoming], null)).toEqual({ added: [], existing: ["a"] });
    expect(h.items()).toHaveLength(1);
  });

  it("marks a result the run found on disk, and makes it again when asked", async () => {
    const h = harness();
    await h.seed();
    const [id] = h.queue.add([incoming], null).added;
    void h.queue.start(settings, options);
    await tick();
    h.queue.applyBackendEvent({
      type: "subtaskStatus",
      jobId: id,
      subtaskIndex: 1,
      status: "skipped",
      reason: "already done",
    });
    h.acquire[0].resolve({ kind: "completed", transcriptPath: "C:\\Out\\a.txt", summary: "Already done" });
    await tick();
    expect(h.item(id).reused).toBe(true);

    expect(h.queue.redo(id)).toEqual({ ok: true });
    expect(h.item(id)).toMatchObject({ transcriptPath: null, acquire: { status: "pending" } });
    expect(h.item(id).reused).toBeUndefined();

    void h.queue.start(settings, options);
    await tick();
    expect(h.acquireSettings[1].redoExisting).toBe(true);
    h.acquire[1].resolve({ kind: "completed", transcriptPath: "C:\\Out\\a (2).txt", summary: "Saved" });
    await tick();
    expect(h.item(id).redo).toBeUndefined();
    expect(h.acquireSettings[0].redoExisting).toBeUndefined();
  });
});

describe("the language whisper detected (card 135)", () => {
  it("is kept on the record and dropped when it is made again in another language", async () => {
    const h = harness();
    await h.seed(row("a", "done", "pending", { artifact: artifact("a") }));
    void h.queue.start(settings, options);
    await tick();
    h.transcribe[0].resolve({
      kind: "done",
      transcriptPath: "C:\\Out\\a.txt",
      summary: "Saved",
      detectedLanguage: "ru",
    });
    await tick();
    expect(h.item("a")).toMatchObject({ language: null, detectedLanguage: "ru" });

    expect(h.queue.redo("a", "uk")).toEqual({ ok: true });
    expect(h.item("a")).toMatchObject({
      language: "uk",
      transcriptPath: null,
      transcribe: { status: "pending" },
    });
    expect(h.item("a").detectedLanguage).toBeUndefined();

    void h.queue.start(settings, { ...options, only: ["a"] });
    await tick();
    expect(h.acquire.map((c) => c.language)).toEqual(["uk"]);
  });

  it("a redo without a language keeps the chosen one", async () => {
    const h = harness();
    await h.seed(row("a", "done", "done", { transcriptPath: "C:\\Out\\a.txt", language: "de" }));
    h.queue.redo("a");
    expect(h.item("a").language).toBe("de");
  });
});

describe("date and title of a record", () => {
  it("dates a new record and titles a playlist by its own name", async () => {
    const h = harness();
    await h.seed();
    const before = Date.now();
    const [id] = h.queue.add(
      [{ kind: "url", source: "https://example.com/p", displayLabel: "p" }],
      null,
    ).added;

    expect(h.item(id).createdAt).toBeGreaterThanOrEqual(before);
    expect(recordTitle(h.item(id))).toBe("p");
    expect(recordTitle(row("x", "pending", "pending", { playlistTitle: " Course " }))).toBe("Course");
  });

  it("loads a queue saved before these fields existed", async () => {
    const h = harness();
    await h.seed(row("old", "done", "done", { transcriptPath: "C:\\Out\\old.txt" }));

    expect(h.queue.getSnapshot().load.status).toBe("ready");
    expect(h.item("old").createdAt).toBeUndefined();
    expect(recordTitle(h.item("old"))).toBe("old");
  });
});

describe("clear all", () => {
  it("does nothing without the confirmation of the caller", async () => {
    const h = harness();
    await h.seed(row("a"));

    expect(await h.queue.clearAll()).toEqual({ ok: false, reason: "notConfirmed" });
    expect(h.items()).toHaveLength(1);
    expect(await h.queue.clearAll({ confirmed: true })).toEqual({ ok: true });
    expect(h.items()).toEqual([]);
  });
});
