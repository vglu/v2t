/** Cards 12/13, B2: states and the intents that need no stage, through `Queue`. */
import { describe, expect, it, vi } from "vitest";
import { artifact, browserPayload, harness, row, tick } from "./testPorts";

describe("add", () => {
  it("queues a source and marks an unsupported link", async () => {
    const h = harness();
    await h.seed();
    const listener = vi.fn();
    h.queue.subscribe(listener);
    const before = h.queue.getSnapshot();

    h.queue.add(
      [
        { kind: "file", source: "C:\\a.mp4", displayLabel: "a" },
        { kind: "url", source: "https://www.tiktok.com/@u/photo/1", displayLabel: "b" },
      ],
      "ru",
    );

    expect(listener).toHaveBeenCalled();
    expect(before.items).toHaveLength(0);
    expect(h.items()).toMatchObject([
      { id: "id1", language: "ru", acquire: { status: "pending" }, transcribe: { status: "pending" } },
      { id: "id2", acquire: { status: "unsupported" }, transcribe: { status: "cancelled" } },
    ]);
  });
});

describe("setLanguage", () => {
  it.each([
    ["pending", "pending", true],
    ["done", "pending", true],
    ["error", "pending", true],
    ["done", "cancelled", true],
    ["done", "done", false],
    ["unsupported", "cancelled", false],
    // A stored `running` is demoted on load: the running rows are tested by a run.
  ] as const)("acquire %s, transcribe %s: allowed %s", async (acquire, transcribe, allowed) => {
    const h = harness();
    await h.seed(row("a", acquire, transcribe, acquire === "done" ? { artifact: artifact("a") } : {}));

    expect(h.queue.setLanguage("a", "de").ok).toBe(allowed);
    expect(h.item("a").language).toBe(allowed ? "de" : null);
  });
});

describe("clear", () => {
  it("clear done drops finished rows and releases nothing", async () => {
    const h = harness();
    await h.seed(row("done", "done", "done"), row("ready", "done", "pending", { artifact: artifact("ready") }));

    h.queue.clearDone();

    expect(h.items().map((it) => it.id)).toEqual(["ready"]);
    expect(h.release).toHaveLength(0);
  });

  it("clear all releases every holding, browser slot included", async () => {
    const h = harness();
    await h.seed(
      row("a", "done", "cancelled", { artifact: artifact("a") }),
      row("b", "done", "error", { browserPrepared: browserPayload("b") }),
      row("c"),
    );

    expect(await h.queue.clearAll({ confirmed: true })).toEqual({ ok: true });

    expect(h.release.map((c) => c.itemId)).toEqual(["a", "b"]);
    expect(h.releaseSlot.map((c) => c.itemId)).toEqual(["b"]);
    expect(h.items()).toEqual([]);
  });

  it("clear all removes the rows although a release failed, and logs it", async () => {
    const h = harness();
    h.auto.release = false;
    await h.seed(row("a", "done", "cancelled", { artifact: artifact("a") }));

    const cleared = h.queue.clearAll({ confirmed: true });
    await tick();
    expect(h.queue.getSnapshot().busyItemIds.has("a")).toBe(true);
    h.queue.add([{ kind: "file", source: "C:\\late.mp4", displayLabel: "late" }], null);
    h.release[0].reject(new Error("file is busy"));

    expect(await cleared).toEqual({ ok: true });
    expect(h.items().map((it) => it.displayLabel)).toEqual(["late"]);
    expect(h.log).toContainEqual({ kind: "releaseError", message: "file is busy", label: "a" });
    expect(h.queue.getSnapshot().busyItemIds.size).toBe(0);
  });
});

describe("backend events", () => {
  it("a resolved playlist and its subtask statuses land on the row", async () => {
    const h = harness();
    await h.seed(row("a"));

    h.queue.applyBackendEvent({
      type: "playlistResolved",
      jobId: "a",
      playlistTitle: "List",
      subtasks: [{ id: "s1", index: 1, title: "one", originalUrl: "u" }],
    });
    const resolved = h.item("a");
    h.queue.applyBackendEvent({ type: "subtaskStatus", jobId: "a", subtaskIndex: 1, status: "skipped", reason: "already done" });

    expect(resolved.subtasks?.[0].status).toBe("pending");
    expect(h.item("a").playlistTitle).toBe("List");
    expect(h.item("a").subtasks?.[0]).toMatchObject({ status: "skipped", reason: "already done" });
  });

  it("a setting that will not be applied lands on the row once", async () => {
    const h = harness();
    await h.seed(row("a"));

    for (const reasonCode of ["visionInput", "visionInput"] as const) {
      h.queue.applyBackendEvent({ type: "settingNotApplied", jobId: "a", field: "generateBrief", reasonCode });
    }
    h.queue.applyBackendEvent({ type: "settingNotApplied", jobId: "a", field: "keepMediaInfo", reasonCode: "visionInput" });

    expect(h.item("a").reasons).toEqual([
      { field: "generateBrief", reasonCode: "visionInput" },
      { field: "keepMediaInfo", reasonCode: "visionInput" },
    ]);
  });
});
