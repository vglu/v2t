/** Card 85: a summary from the finished text where Rust makes none itself. */
import { afterEach, describe, expect, it, vi } from "vitest";
import { briefFromTranscript } from "../invokeSafe";
import { artifact, browserPayload, harness, row, settings, tick } from "./testPorts";

const withBrief = { ...settings, generateBrief: true, geminiApiKey: "test-key" };
const options = { canDownloadUrls: true };
const summary = { scenario: "summary" as const };

describe("summary of a ready text", () => {
  it("is made after subtitles or text recognition, without a video", async () => {
    const h = harness();
    await h.seed(row("a", "pending", "pending", summary));
    const run = h.queue.start(withBrief, options);
    await tick();
    h.acquire[0].resolve({ kind: "completed", transcriptPath: "C:\\Out\\a.txt", summary: "ok" });
    await tick();

    expect(h.brief.map((c) => [c.transcriptPath, c.video])).toEqual([["C:\\Out\\a.txt", null]]);
    expect(h.queue.getSnapshot().running).toBe(true);
    h.brief[0].resolve("C:\\Out\\a.brief.pdf");
    await run;
  });

  it("is made after the in-app transcription", async () => {
    const h = harness();
    await h.seed(row("a", "done", "pending", { ...summary, browserPrepared: browserPayload("a") }));
    void h.queue.start(withBrief, options);
    await tick();
    h.transcribe[0].resolve({ kind: "done", transcriptPath: "C:\\Out\\a.txt", summary: "ok" });
    await tick();

    expect(h.brief).toHaveLength(1);
  });

  it("is not asked for twice where the transcription stage makes it", async () => {
    const h = harness();
    await h.seed(row("a", "done", "pending", { ...summary, artifact: artifact("a") }));
    void h.queue.start(withBrief, options);
    await tick();
    h.transcribe[0].resolve({ kind: "done", transcriptPath: "C:\\Out\\a.txt", summary: "ok" });
    await tick();

    expect(h.brief).toHaveLength(0);
  });

  it("is not made for a text record", async () => {
    const h = harness();
    await h.seed(row("a"));
    void h.queue.start(withBrief, options);
    await tick();
    h.acquire[0].resolve({ kind: "completed", transcriptPath: "C:\\Out\\a.txt", summary: "ok" });
    await tick();

    expect(h.brief).toHaveLength(0);
  });
});

describe("briefFromTranscript", () => {
  afterEach(() => vi.doUnmock("@tauri-apps/api/core"));

  it("asks for a summary of the file alone", async () => {
    const invoke = vi.fn().mockResolvedValue("C:\\Out\\talk.brief.pdf");
    vi.doMock("@tauri-apps/api/core", () => ({ invoke }));

    await expect(briefFromTranscript("job", "C:\\talk.srt", withBrief)).resolves.toBe(
      "C:\\Out\\talk.brief.pdf",
    );
    expect(invoke).toHaveBeenCalledWith("run_brief_for_item", {
      jobId: "job",
      transcriptPath: "C:\\talk.srt",
      videoPath: null,
      settings: withBrief,
    });
  });
});
