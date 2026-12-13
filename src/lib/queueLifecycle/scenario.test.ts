/** Card 91: the summary is the choice of the record, not of a global switch. */
import { describe, expect, it } from "vitest";
import { missingFor } from "./readiness";
import { artifact, harness, row, settings, tick } from "./testPorts";

const ready = { ...settings, geminiApiKey: "test-key" };
const notReady = { ...settings, geminiApiKey: "", generateBrief: true };
const options = { canDownloadUrls: true };
const completed = (id: string) => ({
  kind: "completed" as const,
  transcriptPath: `C:\\Out\\${id}.txt`,
  summary: "ok",
});
const saved = { kind: "done" as const, transcriptPath: "C:\\Out\\a.txt", summary: "ok" };
const finished = (extra = {}) =>
  row("a", "done", "done", { transcriptPath: "C:\\Out\\a.txt", ...extra });

describe("scenario of a record", () => {
  it("decides the summary row by row, whatever the global switch says", async () => {
    const h = harness();
    await h.seed(row("t", "pending", "pending", { scenario: "text" }), row("s", "pending", "pending", { scenario: "summary" }));
    const run = h.queue.start(ready, options);
    await tick();
    h.acquire[0].resolve(completed("t"));
    h.acquire[1].resolve(completed("s"));
    await tick();

    expect(h.brief.map((c) => c.job.id)).toEqual(["s"]);
    h.brief[0].resolve("C:\\Out\\s.pdf");
    await run;
  });

  it("is what the transcription stage is asked for", async () => {
    const h = harness();
    await h.seed(
      row("t", "done", "pending", { scenario: "text", artifact: artifact("t") }),
      row("s", "done", "pending", { scenario: "summary", artifact: artifact("s") }),
    );
    void h.queue.start({ ...ready, generateBrief: true }, options);
    await tick();

    expect(h.transcribeSettings.map((s) => s.generateBrief)).toEqual([false, true]);
  });

  it("is given to new rows by the caller, text by default", () => {
    const h = harness();
    const source = (name: string) => ({ kind: "file" as const, source: name, displayLabel: name });
    h.queue.add([source("a.mp4")], null);
    h.queue.add([source("b.mp4")], null, "summary");

    expect(h.items().map((it) => it.scenario)).toEqual(["text", "summary"]);
  });

  it.each(["summary", "text"] as const)(
    "of an old unfinished row is the default given after the load (%s)",
    async (scenario) => {
      const h = harness();
      await h.seed(
        row("waiting"),
        row("stopped", "done", "cancelled", { artifact: artifact("stopped") }),
        row("ready", "done", "done"),
        row("kept", "pending", "pending", { scenario: "text" }),
      );

      h.queue.applyDefaultScenario(scenario);

      expect(h.items().map((it) => it.scenario)).toEqual([scenario, scenario, "text", "text"]);
    },
  );
});

describe("setScenarioForPending", () => {
  it("changes only the rows no stage has started on and no run holds", async () => {
    const h = harness();
    const text = { scenario: "text" as const };
    await h.seed(
      row("running", "pending", "pending", text),
      row("pending", "pending", "pending", text),
      row("downloaded", "done", "pending", { ...text, artifact: artifact("downloaded") }),
      row("ready", "done", "done", text),
    );
    void h.queue.start({ ...ready, acquireConcurrency: 1, transcribeConcurrency: 0 }, options);
    await tick();
    h.queue.add([{ kind: "file", source: "late.mp4", displayLabel: "late" }], null);

    h.queue.setScenarioForPending("summary");

    // Card 138: the run was asked about as it started; its rows keep that.
    expect(h.items().map((it) => it.scenario)).toEqual(["text", "text", "text", "text", "summary"]);
    h.queue.setScenarioForPending("text");
    expect(h.items()[4].scenario).toBe("text");
  });
});

describe("setScenarioForPending without a run", () => {
  it("leaves a downloaded and a finished record as they are", async () => {
    const h = harness();
    const text = { scenario: "text" as const };
    await h.seed(
      row("pending", "pending", "pending", text),
      row("downloaded", "done", "pending", { ...text, artifact: artifact("downloaded") }),
      row("ready", "done", "done", text),
    );

    h.queue.setScenarioForPending("summary");

    expect(h.items().map((it) => it.scenario)).toEqual(["summary", "text", "text"]);
  });
});

describe("what a record lacks, before the start", () => {
  it("is logged with its code, row by row", async () => {
    const h = harness();
    await h.seed(
      row("link"),
      row("file", "pending", "pending", { kind: "file", scenario: "summary" }),
      row("fine", "pending", "pending", { kind: "file", scenario: "text" }),
    );

    void h.queue.start(notReady, { canDownloadUrls: false });

    expect(h.log.filter((e) => e.kind === "missing")).toEqual([
      { kind: "missing", code: "ytDlpMissing", label: "link" },
      { kind: "missing", code: "summaryNotConfigured", label: "file" },
    ]);
    // The file rows run all the same; the link waits.
    expect(h.acquire.map((c) => c.job.id)).toEqual(["file", "fine"]);
  });
});

describe("a failed summary", () => {
  it("leaves the text ready, and the repeat recognises nothing again", async () => {
    const h = harness();
    await h.seed(row("a", "pending", "pending", { scenario: "summary" }));
    const run = h.queue.start(ready, options);
    await tick();
    h.acquire[0].resolve(completed("a"));
    await tick();
    h.brief[0].reject(new Error("service is down"));
    await run;

    expect(h.item("a").transcribe.status).toBe("done");
    expect(h.item("a").transcriptPath).toBe("C:\\Out\\a.txt");
    expect(h.log).toContainEqual({ kind: "briefFailed", label: "a", message: "service is down" });

    void h.queue.retryBrief("a", ready);
    expect(h.brief).toHaveLength(2);
    expect(h.acquire).toHaveLength(1);
    expect(h.transcribe).toHaveLength(0);
  });
});

describe("makeSummary on a finished text record", () => {
  it("changes the scenario and runs the summary stage alone", async () => {
    const h = harness();
    await h.seed(finished({ scenario: "text" }));

    const asked = h.queue.makeSummary("a", ready);
    expect(h.item("a").scenario).toBe("summary");
    expect(h.brief.map((c) => c.transcriptPath)).toEqual(["C:\\Out\\a.txt"]);
    h.brief[0].resolve("C:\\Out\\a.pdf");

    expect(await asked).toEqual({ ok: true });
    expect(h.acquire).toHaveLength(0);
    expect(h.transcribe).toHaveLength(0);
    expect(h.item("a").transcribe.status).toBe("done");
  });

  it("is refused while the text is not ready", async () => {
    const h = harness();
    await h.seed(row("a", "pending", "pending", { scenario: "text" }));

    expect(await h.queue.makeSummary("a", ready)).toEqual({ ok: false, reason: "notAllowed" });
    expect(h.item("a").scenario).toBe("text");
    expect(h.brief).toHaveLength(0);
  });
});

describe("a language model that is not set up", () => {
  it("does not stop the text, and the summary answers summaryNotConfigured", async () => {
    const h = harness();
    await h.seed(row("a", "done", "pending", { scenario: "summary", artifact: artifact("a") }));
    const run = h.queue.start(notReady, options);
    await tick();
    expect(h.transcribeSettings[0].generateBrief).toBe(false);
    h.transcribe[0].resolve(saved);
    await run;

    expect(h.item("a").transcribe.status).toBe("done");
    expect(h.item("a").summaryIssue).toBe("summaryNotConfigured");
    expect(h.brief).toHaveLength(0);
  });

  it("is reported after subtitles too", async () => {
    const h = harness();
    await h.seed(row("a", "pending", "pending", { scenario: "summary" }));
    const run = h.queue.start(notReady, options);
    await tick();
    h.acquire[0].resolve(completed("a"));
    await run;

    expect(h.item("a").summaryIssue).toBe("summaryNotConfigured");
    expect(h.brief).toHaveLength(0);
  });

  it("refuses a repeat without a request, until it is set up", async () => {
    const h = harness();
    await h.seed(finished({ scenario: "text" }));

    expect(await h.queue.makeSummary("a", notReady)).toEqual({
      ok: false,
      reason: "summaryNotConfigured",
    });
    expect(h.item("a").summaryIssue).toBe("summaryNotConfigured");
    expect(h.brief).toHaveLength(0);

    void h.queue.retryBrief("a", ready);
    expect(h.item("a").summaryIssue).toBeUndefined();
    expect(h.brief).toHaveLength(1);
  });
});

describe("missingFor", () => {
  const noTools = { ytDlpAvailable: false };

  it("asks yt-dlp only of a link that still has to be downloaded", () => {
    expect(missingFor(row("a"), ready, noTools)).toEqual(["ytDlpMissing"]);
    expect(missingFor(row("a", "pending", "pending", { kind: "file" }), ready, noTools)).toEqual([]);
    expect(missingFor(row("a", "done", "pending"), ready, noTools)).toEqual([]);
  });

  it("asks the language model only of the summary scenario", () => {
    const tools = { ytDlpAvailable: true };
    expect(missingFor(row("a", "pending", "pending", { scenario: "text" }), notReady, tools)).toEqual([]);
    expect(missingFor(row("a", "pending", "pending", { scenario: "summary" }), notReady, tools)).toEqual([
      "summaryNotConfigured",
    ]);
  });
});
