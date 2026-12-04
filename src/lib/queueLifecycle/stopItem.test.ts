/** Card 97: "Stop" on one record leaves the others of the run alone. */
import { describe, expect, it } from "vitest";
import { artifact, harness, settings, tick } from "./testPorts";
import { row } from "./testPorts";

const start = async (h: ReturnType<typeof harness>) => {
  void h.queue.start(settings, { canDownloadUrls: true });
  await tick();
};

describe("stopItem", () => {
  it("cancels the stage of that record only", async () => {
    const h = harness();
    await h.seed(row("a"), row("b"));
    await start(h);
    expect([...h.queue.getSnapshot().runItemIds]).toEqual(["a", "b"]);

    h.queue.stopItem("a");
    expect(h.cancel.map((c) => c.itemId)).toEqual(["a"]);

    h.acquire[0].resolve({ kind: "cancelled" });
    h.acquire[1].resolve({ kind: "ready", artifact: artifact("b") });
    await tick();
    expect(h.item("a").acquire.status).toBe("cancelled");
    expect(h.item("b").transcribe.status).toBe("running");
  });

  it("does not transcribe a download that finished after the stop", async () => {
    const h = harness();
    await h.seed(row("a"));
    await start(h);

    h.queue.stopItem("a");
    h.acquire[0].resolve({ kind: "ready", artifact: artifact("a") });
    await tick();

    expect(h.transcribe).toHaveLength(0);
    expect(h.item("a").transcribe.status).toBe("cancelled");
    expect(h.item("a").artifact).toBeDefined();
    expect(h.queue.getSnapshot().running).toBe(false);
  });

  it("takes a record still waiting out of the run", async () => {
    const h = harness();
    await h.seed(row("a"), row("b"), row("c"));
    await start(h);

    h.queue.stopItem("c");
    h.acquire[0].resolve({ kind: "failed", message: "x" });
    await tick();

    expect(h.item("c").acquire.status).toBe("cancelled");
    expect(h.acquire).toHaveLength(2);
  });
});

describe("a summary that failed", () => {
  it("stays on the record, with the text ready", async () => {
    const h = harness();
    await h.seed(row("a", "done", "done", { transcriptPath: "C:\\Out\\a.txt" }));

    const asked = h.queue.retryBrief("a", settings);
    h.brief[0].reject(new Error("model is away"));
    await asked;

    expect(h.item("a").summaryIssue).toBe("summaryFailed");
    expect(h.item("a").transcribe.status).toBe("done");
  });

  it("is taken from the backend warning", async () => {
    const h = harness();
    await h.seed(row("a", "done", "done"));
    h.queue.applyBackendEvent({ type: "summaryFailed", jobId: "a" });
    expect(h.item("a").summaryIssue).toBe("summaryFailed");
  });
});
