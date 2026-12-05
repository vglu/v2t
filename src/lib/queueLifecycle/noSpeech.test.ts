/** Card 101: a run that wrote an empty text marks the record. */
import { describe, expect, it } from "vitest";
import { createQueue } from "./queue";
import { artifact, browserPayload, harness, row, settings, tick } from "./testPorts";

describe("no summary of an empty text", () => {
  const summary = { scenario: "summary" as const };
  const done = { transcriptPath: "C:\\Out\\a.txt", summary: "ok" };

  it.each([true, false])("after the in-app transcription, silent: %s", async (silent) => {
    const h = harness({ noSpeech: async () => silent });
    await h.seed(row("a", "done", "pending", { ...summary, browserPrepared: browserPayload("a") }));
    void h.queue.start(settings, { canDownloadUrls: true });
    await tick();
    h.transcribe[0].resolve({ kind: "done", ...done });
    await tick();

    expect(h.brief).toHaveLength(silent ? 0 : 1);
    expect(Boolean(h.item("a").noSpeech)).toBe(silent);
  });

  it.each([true, false])("after subtitles or text recognition, silent: %s", async (silent) => {
    const h = harness({ noSpeech: async () => silent });
    await h.seed(row("a", "pending", "pending", summary));
    void h.queue.start(settings, { canDownloadUrls: true });
    await tick();
    h.acquire[0].resolve({ kind: "completed", ...done });
    await tick();

    expect(h.brief).toHaveLength(silent ? 0 : 1);
    expect(h.item("a").transcribe.status).toBe("done");
    expect(Boolean(h.item("a").noSpeech)).toBe(silent);
  });
});

describe("a finished stage with an empty text", () => {
  it.each([true, false])("marks the record by what the port reads: %s", async (empty) => {
    const queue = createQueue({
      stages: {
        acquire: async () => ({ kind: "ready", artifact: artifact("a") }),
        transcribe: async () => ({ kind: "done", transcriptPath: "C:\\Out\\a.txt", summary: "Saved" }),
        brief: async () => "",
        cancel: async () => {},
        releaseSlot: async () => {},
        release: async () => {},
        noSpeech: async () => empty,
      },
      store: { load: async () => ({ status: "unavailable" }), save: async () => {} },
      newId: () => "id",
      log: () => {},
    });
    await queue.load();
    queue.add([{ kind: "file", source: "D:\\a.mp4", displayLabel: "a" }], null);
    await queue.start(settings, { canDownloadUrls: true });
    await tick();

    const [row] = queue.getSnapshot().items;
    expect(row.transcribe.status).toBe("done");
    expect(Boolean(row.noSpeech)).toBe(empty);

    queue.redo(row.id);
    expect(queue.getSnapshot().items[0].noSpeech).toBeUndefined();
  });
});
