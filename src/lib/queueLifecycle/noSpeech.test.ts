/** Card 101: a run that wrote an empty text marks the record. */
import { describe, expect, it } from "vitest";
import { createQueue } from "./queue";
import { artifact, settings, tick } from "./testPorts";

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
