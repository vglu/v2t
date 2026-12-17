/** Card 154: autosave. One `apply` in flight per record, nothing typed is lost. */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createEditor, type EditPorts } from "./edits";
import type { PhraseText } from "./editMapping";
import type { RecordDoc } from "./record";

function record(...texts: string[]): RecordDoc {
  return {
    id: "rec-1",
    title: "Meeting",
    madeBy: "local",
    hasTimes: true,
    durationMs: 10_000,
    revision: 0,
    canUndo: false,
    canRedo: false,
    speakers: [],
    phrases: texts.map((text, i) => ({
      id: i + 1,
      kind: "speech",
      startMs: i * 1_000,
      endMs: i * 1_000 + 900,
      text,
      speakerId: null,
    })),
    paragraphs: [
      { phraseIds: texts.map((_, i) => i + 1), speakerId: null, startMs: 0, endMs: 1_900 },
    ],
  };
}

/** The store of Rust, as far as the window sees it. */
function store(start: RecordDoc) {
  let doc = structuredClone(start);
  const past: string[][] = [];
  let future: string[][] = [];
  const texts = () => doc.phrases.map((p) => p.text);
  const set = (all: string[]) => {
    doc = {
      ...doc,
      revision: doc.revision! + 1,
      phrases: doc.phrases.map((p, i) => ({ ...p, text: all[i] })),
      canUndo: past.length > 0,
      canRedo: future.length > 0,
    };
    return doc.revision!;
  };
  const applied: Array<{ base: number; texts: PhraseText[] }> = [];
  const pending: boolean[] = [];
  let running = 0;
  let most = 0;
  const separations: Array<{ base: number; id: number }> = [];
  const ports: EditPorts = {
    async applySeparation(_id, base, id) {
      if (base !== doc.revision) throw "record-revision-conflict: changed";
      separations.push({ base, id });
      past.push(texts());
      return set(texts());
    },
    async op() {
      return doc.revision!;
    },
    async apply(_id, base, changes) {
      most = Math.max(most, ++running);
      await new Promise((done) => setTimeout(done, 50));
      running -= 1;
      if (base !== doc.revision) throw "record-revision-conflict: changed";
      applied.push({ base, texts: changes });
      past.push(texts());
      future = [];
      return set(
        texts().map((text, i) => changes.find((c) => c.phraseId === i + 1)?.text ?? text),
      );
    },
    async undo() {
      const before = past.pop();
      if (!before) return doc.revision!;
      future.push(texts());
      return set(before);
    },
    async redo() {
      const next = future.pop();
      if (!next) return doc.revision!;
      past.push(texts());
      return set(next);
    },
    async read() {
      return structuredClone(doc);
    },
    pending: (value) => pending.push(value),
  };
  return {
    separations,
    ports,
    applied,
    pending,
    texts,
    most: () => most,
    /** Another writer. */
    change: (all: string[]) => set(all),
  };
}

const START = record("Helo there.", "How are you?");

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

const run = (ms: number) => vi.advanceTimersByTimeAsync(ms);

function opened(start = START) {
  const rust = store(start);
  const editor = createEditor(start, rust.ports);
  editor.open(1, [1, 2]);
  return { rust, editor };
}

describe("the editor of a record", () => {
  it("saves one second after the last key, not before", async () => {
    const { rust, editor } = opened();
    editor.type("Hell there. How are you?");
    await run(900);
    editor.type("Hello there. How are you?");
    await run(900);
    expect(rust.applied).toEqual([]);

    await run(200);
    expect(rust.applied).toEqual([{ base: 0, texts: [{ phraseId: 1, text: "Hello there." }] }]);
    expect(editor.snapshot().saved).toBe(1);
    expect(editor.snapshot().doc.revision).toBe(1);
    expect(editor.snapshot().doc.canUndo).toBe(true);
  });

  it("sends two quick autosaves one after the other, none refused", async () => {
    const { rust, editor } = opened();
    editor.type("Hello there. How are you?");
    const first = editor.flush();
    editor.type("Hello there. Who are you?");
    const second = editor.flush();
    await run(200);

    expect(await Promise.all([first, second])).toEqual([true, true]);
    expect(rust.applied.map((a) => a.base)).toEqual([0, 1]);
    expect(rust.most()).toBe(1);
    expect(rust.texts()).toEqual(["Hello there.", "Who are you?"]);
  });

  it("reads the record again after a conflict and applies the paragraph anew", async () => {
    const { rust, editor } = opened();
    rust.change(["Helo there.", "Changed elsewhere."]);
    editor.type("Hello there. How are you?");
    const saved = editor.flush();
    await run(200);

    expect(await saved).toBe(true);
    expect(rust.texts()).toEqual(["Hello there.", "How are you?"]);
    expect(editor.snapshot().doc.revision).toBe(2);
  });

  it("keeps what was typed when it could not be saved, and tries again", async () => {
    const { rust, editor } = opened();
    const apply = rust.ports.apply;
    rust.ports.apply = () => Promise.reject("records database: disk is full");
    editor.type("Hello there. How are you?");
    await run(1_100);

    expect(editor.snapshot().failed).toBe(true);
    expect(editor.snapshot().session?.text).toBe("Hello there. How are you?");
    expect(await editor.close()).toBe(false);
    expect(editor.snapshot().session).not.toBeNull();

    rust.ports.apply = apply;
    const saved = editor.close();
    await run(100);
    expect(await saved).toBe(true);
    expect(editor.snapshot().failed).toBe(false);
    expect(editor.snapshot().session).toBeNull();
    expect(rust.texts()[0]).toBe("Hello there.");
  });

  it("does not leave a paragraph whose text could not be saved", async () => {
    const two = record("First.", "Second.");
    two.paragraphs = [1, 2].map((id) => ({ ...two.paragraphs[0], phraseIds: [id] }));
    const rust = store(two);
    const editor = createEditor(two, rust.ports);
    rust.ports.apply = () => Promise.reject("records database: disk is full");
    editor.open(1, [1]);
    editor.type("First, typed.");
    const moved = editor.open(2, [2]);
    await run(100);
    await moved;

    expect(editor.snapshot().session).toEqual({ block: 1, text: "First, typed." });
    expect(editor.snapshot().failed).toBe(true);
  });

  it("says that something is unsaved from the first key until it is stored", async () => {
    const { rust, editor } = opened();
    expect(rust.pending).toEqual([]);
    editor.type("Hello there. How are you?");
    expect(rust.pending).toEqual([true]);
    await run(1_010);
    expect(rust.pending).toEqual([true]);
    await run(100);
    expect(rust.pending).toEqual([true, false]);
  });

  it("undoes and redoes what was saved, and the field follows", async () => {
    const { rust, editor } = opened();
    editor.type("Hello there. How are you?");
    expect(editor.unsaved()).toBe(true);
    await run(1_100);
    expect(editor.unsaved()).toBe(false);

    await editor.undo();
    expect(rust.texts()).toEqual(["Helo there.", "How are you?"]);
    expect(editor.snapshot().session?.text).toBe("Helo there. How are you?");
    expect(editor.snapshot().doc.canRedo).toBe(true);

    await editor.redo();
    expect(editor.snapshot().session?.text).toBe("Hello there. How are you?");
  });

  it("keeps what is typed while an undo is on its way", async () => {
    const { rust, editor } = opened();
    editor.type("Hello there. How are you?");
    await run(1_100);
    const undone = editor.undo();
    editor.type("Hello there. How are you now?");
    await undone;

    expect(editor.snapshot().session?.text).toBe("Hello there. How are you now?");
    await run(1_200);
    expect(rust.texts()).toEqual(["Hello there.", "How are you now?"]);
  });

  it("stores what is typed before it applies the speakers, and leaves the field", async () => {
    const world = store(record("One.", "Two."));
    const editor = createEditor(record("One.", "Two."), world.ports);
    await editor.open(1, [1, 2]);
    editor.type("One! Two.");
    const applied = editor.applySeparation(7);
    // No field opens on phrases that are being cut.
    await editor.open(1, [1, 2]);
    await vi.advanceTimersByTimeAsync(200);
    expect(await applied).toBe(true);
    expect(world.separations).toEqual([{ base: 1, id: 7 }]);
    expect(editor.snapshot().session).toBeNull();
    expect(editor.snapshot().doc.phrases[0].text).toBe("One!");
  });

  it("puts the paragraph back as it was on cancel", async () => {
    const { rust, editor } = opened();
    editor.type("Hello there. How are you?");
    await run(1_100);
    editor.type("Hello there. How are we?");
    const gone = editor.cancel();
    await run(200);
    await gone;

    expect(rust.texts()).toEqual(["Helo there.", "How are you?"]);
    expect(editor.snapshot().session).toBeNull();
  });

  it.each(["undo", "redo"] as const)(
    "saves, moves to another paragraph and closes after a failed %s",
    async (walk) => {
      const two = record("First.", "Second.");
      two.paragraphs = [1, 2].map((id) => ({ ...two.paragraphs[0], phraseIds: [id] }));
      const rust = store(two);
      const editor = createEditor(two, rust.ports);
      await editor.open(1, [1]);
      rust.ports[walk] = () => Promise.reject("records database: disk is full");
      expect(await editor[walk]()).toBe(false);

      expect(await editor.flush()).toBe(true);
      await editor.open(2, [2]);
      expect(editor.snapshot().session?.block).toBe(2);
      expect(await editor.close()).toBe(true);
      expect(editor.snapshot().session).toBeNull();
    },
  );

  it("saves and closes after a revert that failed", async () => {
    const { rust, editor } = opened();
    editor.type("Hello there. How are you?");
    await run(1_100);
    rust.ports.apply = () => Promise.reject("records database: disk is full");
    const reverted = editor.cancel();
    await run(100);
    expect(await reverted).toBe(false);

    expect(await editor.flush()).toBe(true);
    await editor.open(1, [1, 2]);
    expect(editor.snapshot().session?.text).toBe("Hello there. How are you?");
    expect(await editor.close()).toBe(true);
  });

  it("says anew that something is unsaved when typing goes on after a failed save", async () => {
    const { rust, editor } = opened();
    rust.ports.apply = () => Promise.reject("records database: disk is full");
    editor.type("Hello there. How are you?");
    await run(1_100);
    rust.pending.length = 0;
    editor.type("Hello there. How are you now?");
    expect(rust.pending).toEqual([true]);
  });

  describe("what is typed is never lost", () => {
    const broken = () => Promise.reject("records database: disk is full");

    /** One stored edit behind, so that there is something to undo. */
    async function withHistory() {
      const made = opened();
      made.editor.type("Hello there. How are you?");
      await run(1_100);
      return { ...made, apply: made.rust.ports.apply };
    }

    it.each([
      ["with the failure on the screen", 1_100],
      ["before the autosave", 0],
    ])("does not undo or redo over a text that cannot be saved, %s", async (_, wait) => {
      const { rust, editor, apply } = await withHistory();
      rust.ports.apply = broken;
      const walked: string[] = [];
      const undo = rust.ports.undo;
      rust.ports.undo = (id) => (walked.push("undo"), undo(id));
      rust.ports.redo = (id) => (walked.push("redo"), undo(id));
      editor.type("Hello there. How are you today?");
      await run(wait);

      for (const walk of ["undo", "redo"] as const) {
        expect(await editor[walk]()).toBe(false);
        expect(editor.snapshot().session?.text).toBe("Hello there. How are you today?");
        expect(editor.snapshot().failed).toBe(true);
      }
      expect(walked).toEqual([]);
      expect(rust.texts()).toEqual(["Hello there.", "How are you?"]);

      rust.ports.apply = apply;
      const closed = editor.close();
      await run(200);
      expect(await closed).toBe(true);
      expect(rust.texts()).toEqual(["Hello there.", "How are you today?"]);
    });

    it.each(["close", "flush"] as const)("%s stores the keys pressed while it saves", async (how) => {
      const { rust, editor } = opened();
      editor.type("Hello there. How are you?");
      const done = editor[how]();
      await run(10);
      editor.type("Hello there. How are you now?");
      await run(300);

      expect(await done).toBe(true);
      expect(rust.texts()).toEqual(["Hello there.", "How are you now?"]);
      expect(editor.unsaved()).toBe(false);
    });

    it("stores the keys pressed while another paragraph is being opened", async () => {
      const two = record("First.", "Second.");
      two.paragraphs = [1, 2].map((id) => ({ ...two.paragraphs[0], phraseIds: [id] }));
      const rust = store(two);
      const editor = createEditor(two, rust.ports);
      await editor.open(1, [1]);
      editor.type("First, typed.");
      const moved = editor.open(2, [2]);
      await run(10);
      editor.type("First, typed again.");
      await run(300);
      await moved;

      expect(rust.texts()).toEqual(["First, typed again.", "Second."]);
      expect(editor.snapshot().session?.block).toBe(2);
    });
  });
});
