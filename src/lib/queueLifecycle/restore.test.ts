/**
 * Cards 12/13, B5: restore and persistence through `Queue`. The restore table
 * repeats `queue_restore_tests.rs` and the `queue_persist.rs` tests.
 */
import { afterEach, describe, expect, it, vi } from "vitest";
import type { QueueItem } from "../../types/queue";
import { artifact, browserPayload, harness, loaded, row, settings, tick } from "./testPorts";
import type { DiskFacts } from "./types";

const missing: DiskFacts = { artifact: "missing", browser: "missing", briefVideoOutsideWorkDir: false };

/** Load rows whose files are all gone. */
async function restartWithoutFiles(...rows: QueueItem[]) {
  const h = harness();
  h.stored.load = loaded(rows, Object.fromEntries(rows.map((r) => [r.id, missing])));
  await h.queue.load();
  return h;
}

describe("restore", () => {
  it.each([
    ["artifact", { artifact: artifact("a") }],
    ["browser", { browserPrepared: browserPayload("a") }],
    ["no payload", {}],
  ])("done without files stays done (%s)", async (_name, extra) => {
    const h = await restartWithoutFiles(row("a", "done", "done", { ...extra, transcriptPath: "C:\\a.txt" }));

    expect(h.item("a")).toMatchObject({ acquire: { status: "done" }, transcribe: { status: "done" }, transcriptPath: "C:\\a.txt" });
    expect(h.item("a").artifact).toBeUndefined();
    expect(h.item("a").browserPrepared).toBeUndefined();
  });

  it.each(["pending", "waiting", "running", "cancelled", "error"] as const)(
    "a finished transcription repairs a damaged acquire (%s)",
    async (status) => {
      const h = await restartWithoutFiles(
        row("a", status, "done", {
          acquire: { status, attempts: 1, detail: "x", failureKind: "rateLimited", nextAttemptAt: 1 },
        }),
      );

      expect(h.item("a").acquire).toEqual({ status: "done", attempts: 1 });
    },
  );

  it("leaves an unsupported pair untouched", async () => {
    const item = row("a", "unsupported", "done");
    const h = await restartWithoutFiles(item);
    // A finished row without a scenario asked for the text.
    expect(h.item("a")).toEqual({ ...item, scenario: "text" });
  });

  // The ground for a later scenario ("a meeting as it happens"): a queue file
  // written by a newer build must load, and its rows must not be touched.
  it.each([
    ["pending", "pending"],
    ["error", "error"],
    ["done", "done"],
  ] as const)("keeps a scenario this build does not know (transcribe %s)", async (status) => {
    const h = await restartWithoutFiles(
      row("a", "pending", status, { scenario: "meeting" as never }),
      row("b", "pending", "pending", { scenario: "text" }),
    );
    expect(h.item("a").scenario).toBe("meeting");
    expect(h.item("a").transcribe.status).toBe(status);
    expect(h.item("b").scenario).toBe("text");
  });

  it.each([
    ["pending", "pending"],
    ["waiting", "pending"],
    ["running", "pending"],
    ["error", "error"],
    ["cancelled", "cancelled"],
  ] as const)("does not mark an unfinished acquire done (%s)", async (saved, restored) => {
    for (const transcribe of ["pending", "error", "cancelled"] as const) {
      const h = await restartWithoutFiles(
        row("a", saved, transcribe, { acquire: { status: saved, attempts: 1, detail: "keep me" } }),
      );
      expect(h.item("a").acquire).toEqual({ status: restored, attempts: 1, detail: "keep me" });
      expect(h.item("a").transcribe.status).toBe(transcribe);
    }
  });

  it("keeps a waiting stage whose next attempt is still ahead", async () => {
    const h = await restartWithoutFiles(
      row("a", "waiting", "pending", { acquire: { status: "waiting", attempts: 0, nextAttemptAt: Date.now() + 60_000 } }),
    );
    expect(h.item("a").acquire.status).toBe("waiting");
  });

  it.each([
    ["pending", "pending"],
    ["running", "pending"],
    ["error", "error"],
    ["cancelled", "cancelled"],
  ] as const)("downloads again when the files are gone (transcribe %s)", async (saved, restored) => {
    for (const extra of [{ artifact: artifact("a") }, { browserPrepared: browserPayload("a") }, {}]) {
      const h = await restartWithoutFiles(
        row("a", "done", saved, { ...extra, acquire: { status: "done", attempts: 1, detail: "old" } }),
      );
      expect(h.item("a").acquire).toEqual({ status: "pending", attempts: 1 });
      expect(h.item("a").transcribe.status).toBe(restored);
      expect(h.item("a").artifact).toBeUndefined();
      expect(h.item("a").browserPrepared).toBeUndefined();
    }
  });

  it("a lost file resets a waiting transcription, whatever its next attempt", async () => {
    const nextAttemptAt = Date.now() + 60_000;
    const h = await restartWithoutFiles(
      row("a", "done", "waiting", {
        artifact: artifact("a"),
        transcribe: { status: "waiting", attempts: 1, nextAttemptAt },
      }),
    );

    expect(h.item("a").transcribe).toEqual({ status: "pending", attempts: 1, nextAttemptAt });
  });

  it("a second load of a ready queue keeps the rows in memory", async () => {
    const h = harness();
    await h.seed(row("a"));
    h.queue.setLanguage("a", "uk");
    h.stored.load = loaded([row("a"), row("b")]);

    await h.queue.load();

    expect(h.items().map((it) => [it.id, it.language])).toEqual([["a", "uk"]]);
    expect(h.queue.getSnapshot().load).toEqual({ status: "ready", error: null });
  });

  it("keeps the payload that is on disk and drops the other", async () => {
    const h = harness();
    const both = row("a", "done", "running", { artifact: artifact("a"), browserPrepared: browserPayload("a") });
    h.stored.load = loaded([both], { a: { artifact: "present", browser: "missing", briefVideoOutsideWorkDir: false } });
    await h.queue.load();

    expect(h.item("a")).toMatchObject({ acquire: { status: "done" }, transcribe: { status: "pending" }, artifact: artifact("a") });
    expect(h.item("a").browserPrepared).toBeUndefined();
  });

  it.each([true, false])("a done row loses its artifact; video outside work dir: %s", async (outside) => {
    const h = harness();
    const item = row("a", "done", "done", { artifact: { ...artifact("a"), videoForBrief: "C:\\v.mp4" } });
    h.stored.load = loaded([item], { a: { artifact: "present", browser: "none", briefVideoOutsideWorkDir: outside } });
    await h.queue.load();

    expect(h.item("a").artifact).toBeUndefined();
    expect(h.item("a").briefVideo).toBe(outside ? "C:\\v.mp4" : undefined);
  });

  it("demotes running subtasks", async () => {
    const h = await restartWithoutFiles(
      row("a", "running", "pending", { subtasks: [{ id: "s", index: 1, title: "t", originalUrl: "u", status: "running" }] }),
    );
    expect(h.item("a").subtasks?.[0].status).toBe("pending");
  });

  it("restored items come first and added ones survive; the counts are logged", async () => {
    const h = harness();
    h.queue.add([{ kind: "file", source: "C:\\new.mp4", displayLabel: "new" }], null);
    h.stored.load = loaded([row("old")], {}, 2);
    await h.queue.load();

    expect(h.items().map((it) => it.displayLabel)).toEqual(["old", "new"]);
    expect(h.log).toEqual([{ kind: "restored", count: 1 }, { kind: "unreadRows", count: 2 }]);
    expect(h.queue.getSnapshot().load).toEqual({ status: "ready", error: null });
  });
});

describe("persistence", () => {
  afterEach(() => vi.useRealTimers());
  const add = (h: ReturnType<typeof harness>) =>
    h.queue.add([{ kind: "file", source: "C:\\a.mp4", displayLabel: "a" }], null);

  it("saves nothing before the load is ready, then once per burst", async () => {
    vi.useFakeTimers();
    const h = harness();
    add(h);
    await vi.advanceTimersByTimeAsync(1000);
    h.stored.load = { status: "failed", error: "locked" };
    await h.queue.load();
    add(h);
    await vi.advanceTimersByTimeAsync(1000);

    expect(h.stored.saved).toHaveLength(0);
    expect(h.queue.getSnapshot().load).toEqual({ status: "failed", error: "locked" });
    expect(h.log).toContainEqual({ kind: "loadFailed", error: "locked" });

    h.stored.load = loaded([row("old")]);
    await h.queue.load();
    add(h);
    await vi.advanceTimersByTimeAsync(399);
    expect(h.stored.saved).toHaveLength(0);
    await vi.advanceTimersByTimeAsync(1);

    expect(h.stored.saved).toHaveLength(1);
    expect(h.stored.saved[0]).toHaveLength(4);
  });

  it("a row keeps the job index of its first run after a restart", async () => {
    const h = harness();
    await h.seed(row("a", "pending", "pending", { jobIndex: 7 }), row("b"));

    void h.queue.start(settings, { canDownloadUrls: true });
    await tick();

    // A row without one gets the first free number, not its place.
    expect(h.acquire.map((call) => call.job.jobIndex)).toEqual([7, 1]);
    expect(h.items().map((it) => it.jobIndex)).toEqual([7, 1]);
  });

  it("an event for an unknown row changes nothing and saves nothing", async () => {
    vi.useFakeTimers();
    const h = harness();
    h.stored.load = loaded([row("a")]);
    await h.queue.load();
    await vi.advanceTimersByTimeAsync(400);
    const before = h.items();
    const saves = h.stored.saved.length;

    h.queue.applyBackendEvent({ type: "subtaskStatus", jobId: "gone", subtaskIndex: 1, status: "done" });
    await vi.advanceTimersByTimeAsync(400);

    expect(h.items()).toBe(before);
    expect(h.stored.saved).toHaveLength(saves);
  });

  it("only the newest read applies", async () => {
    const h = harness();
    h.stored.load = loaded([row("first")]);
    const first = h.queue.load();
    h.stored.load = loaded([row("second")]);
    await Promise.all([first, h.queue.load()]);
    await tick();

    expect(h.items().map((it) => it.id)).toEqual(["second"]);
  });

  it("a run is refused while the first read is in progress", async () => {
    const h = harness();
    add(h);
    expect(await h.queue.start(settings, { canDownloadUrls: true })).toEqual({ ok: false, reason: "notLoaded" });
  });
});
