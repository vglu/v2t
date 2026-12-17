/**
 * Card 154: the editing of one record. A paragraph is typed into; a second
 * after the last key, on leaving it and before the window closes the change is
 * stored, one `apply` at a time. What is typed lives here, not on the screen:
 * a screen that is left does not take it along.
 */
import { mapEdit, paragraphText, type PhraseText } from "./editMapping";
import { editing, heldClose, type RecordDoc } from "./record";
import type { VersionRef } from "./versions";

/** From the last key to the save. */
export const SAVE_AFTER_MS = 1_000;

export type EditPorts = {
  apply(recordId: string, baseRevision: number, texts: PhraseText[]): Promise<number>;
  /** Gives the phrases the speakers of a stored separation (card 156). */
  applySeparation(recordId: string, baseRevision: number, separationId: number): Promise<number>;
  /** Any other operation of Rust's `Op` (card 157: names, merging, moving of speakers). */
  op(recordId: string, baseRevision: number, op: DocOp): Promise<number>;
  undo(recordId: string): Promise<number>;
  redo(recordId: string): Promise<number>;
  read(recordId: string): Promise<RecordDoc>;
  /** Something typed is not stored yet, or all of it is again. */
  pending(pending: boolean): void;
};

/** The operations on the speakers of a record, as `apply_record_op` takes them. */
export type SpeakerOp =
  | { kind: "renameSpeaker"; speakerId: number; name: string | null }
  | { kind: "mergeSpeakers"; from: number; into: number }
  | {
      kind: "assignSpeaker";
      phrases: number[];
      to: { kind: "existing"; speakerId: number } | { kind: "new" };
    };

/** Card 155: every match in the speech of the record is replaced, as one change. */
export type ReplaceAllOp = {
  kind: "replaceAll";
  find: string;
  replace: string;
  caseSensitive: boolean;
  wholeWord: boolean;
};

/** Card 159: the document becomes a stored version or the original, as a new revision. */
export type RestoreVersionOp = { kind: "restoreVersion"; version: VersionRef };

export type DocOp = SpeakerOp | ReplaceAllOp | RestoreVersionOp;

export type Session = {
  /** The paragraph: the id of its first phrase. */
  block: number;
  /** What the field holds. */
  text: string;
};

export type EditorSnapshot = {
  doc: RecordDoc;
  session: Session | null;
  /** The paragraph whose change was stored last. */
  saved: number | null;
  /** The last save did not go through; the text is still in the field. */
  failed: boolean;
};

export type Editor = ReturnType<typeof createEditor>;

type Phrase = { id: number; text: string };

export function createEditor(first: RecordDoc, ports: EditPorts) {
  let state: EditorSnapshot = { doc: first, session: null, saved: null, failed: false };
  const listeners = new Set<() => void>();
  // The phrases of the paragraph when its editing began.
  let baseline: Phrase[] = [];
  /** The text the store has or is being given; `null` after a save failed. */
  let queued: string | null = "";
  /** The latest save and the text it was given. */
  let sent: { text: string; done: Promise<boolean> } | null = null;
  let running = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let tail: Promise<boolean> = Promise.resolve(true);
  let told = false;
  // Phrases are being cut and merged: no field opens on the old ones.
  let separating = false;

  const unsaved = () => state.session !== null && state.session.text !== queued;
  const busy = () => unsaved() || running > 0;

  function set(next: Partial<EditorSnapshot>) {
    state = { ...state, ...next };
    for (const listener of [...listeners]) listener();
  }

  function tell() {
    if (busy() === told) return;
    told = !told;
    ports.pending(told);
  }

  /** One thing at a time; `false` when it failed. */
  function enqueue(work: () => Promise<void>): Promise<boolean> {
    running += 1;
    tail = tail.then(async () => {
      try {
        await work();
        set({ failed: false });
        return true;
      } catch {
        set({ failed: true });
        return false;
      } finally {
        running -= 1;
        tell();
      }
    });
    tell();
    return tail;
  }

  const phrasesOf = (ids: readonly number[]) => {
    const texts = new Map(state.doc.phrases.map((p) => [p.id, p]));
    return ids.flatMap((id) => {
      const phrase = texts.get(id);
      // A span that was not recognised is not typed into.
      return phrase?.kind === "speech" ? [{ id, text: phrase.text }] : [];
    });
  };

  async function store(changes: () => PhraseText[], block: number) {
    for (let attempt = 0; attempt < 3; attempt += 1) {
      const texts = changes();
      if (!texts.length) return;
      const { id, revision = 0 } = state.doc;
      try {
        const next = await ports.apply(id, revision, texts);
        const by = new Map(texts.map((t) => [t.phraseId, t.text]));
        set({
          saved: block,
          doc: {
            ...state.doc,
            revision: next,
            canUndo: true,
            canRedo: false,
            phrases: state.doc.phrases.map((p) =>
              by.has(p.id) ? { ...p, text: by.get(p.id)! } : p,
            ),
          },
        });
        return;
      } catch (e) {
        if (!String(e).startsWith("record-revision-conflict")) throw e;
        set({ doc: await ports.read(id) });
      }
    }
    throw new Error("record-revision-conflict");
  }

  function save(): Promise<boolean> {
    clearTimeout(timer);
    const { session } = state;
    // Nothing new to store: a failed undo or revert before does not count.
    if (!session || session.text === queued) {
      return sent && sent.text === queued ? sent.done : tail.then(() => true);
    }
    const { block, text } = session;
    const from = baseline;
    queued = text;
    const done = enqueue(async () => {
      try {
        await store(() => mapEdit(from, text, phrasesOf(from.map((p) => p.id))), block);
      } catch (e) {
        // Still to be saved.
        if (queued === text) queued = null;
        throw e;
      }
    });
    sent = { text, done };
    return done;
  }

  /** Saves until nothing typed is left, also what is typed while it saves. */
  async function storeAll() {
    const block = state.session?.block;
    do {
      if (!(await save())) return false;
    } while (state.session?.block === block && unsaved());
    return true;
  }

  /** Both fields start anew from what the store holds. */
  function rebase(block: number) {
    const paragraph = state.doc.paragraphs.find((p) => p.phraseIds[0] === block);
    baseline = phrasesOf(paragraph?.phraseIds ?? []);
    const text = paragraphText(baseline);
    queued = text;
    sent = null;
    set({ session: paragraph ? { block, text } : null });
  }

  function step(walk: "undo" | "redo") {
    const saving = save();
    // What the field holds when the key is pressed, not when the store gets to it.
    const typed = state.session?.text;
    return enqueue(async () => {
      // The history is not walked over a text that is only in the field.
      if (!(await saving)) throw new Error("not saved");
      await ports[walk](state.doc.id);
      set({ doc: await ports.read(state.doc.id), saved: null });
      // Keys pressed meanwhile are not thrown away.
      if (state.session && state.session.text === typed) rebase(state.session.block);
    });
  }

  /** Saves and leaves the field, then makes one change of the document that
   * can be taken back; `false` when either did not go through. */
  async function change(make: (recordId: string, revision: number) => Promise<number>) {
    separating = true;
    try {
      if (!(await storeAll())) return false;
      if (state.session) end();
      return await enqueue(async () => {
        for (let attempt = 0; ; attempt += 1) {
          const { id, revision = 0 } = state.doc;
          try {
            await make(id, revision);
            break;
          } catch (e) {
            if (attempt > 1 || !String(e).startsWith("record-revision-conflict")) throw e;
            set({ doc: await ports.read(id) });
          }
        }
        set({ doc: await ports.read(state.doc.id), saved: null });
      });
    } finally {
      separating = false;
    }
  }

  function end() {
    baseline = [];
    queued = "";
    sent = null;
    set({ session: null });
    tell();
  }

  return {
    subscribe(listener: () => void) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    snapshot: () => state,
    listened: () => listeners.size > 0,
    busy,
    unsaved,
    /** The record was read again; an older reading changes nothing. */
    adopt(doc: RecordDoc) {
      if (doc !== state.doc && !busy() && (doc.revision ?? 0) >= (state.doc.revision ?? 0)) {
        set({ doc });
      }
    },
    /** Starts typing into a paragraph; the one before is saved first, and
     * stays if it cannot be. */
    async open(block: number, phraseIds: readonly number[]) {
      if (separating || state.session?.block === block) return;
      // Nothing to wait for without a field: the new one is there at once.
      if (state.session && !(await storeAll())) return;
      baseline = phrasesOf(phraseIds);
      const text = paragraphText(baseline);
      queued = text;
      sent = null;
      set({ session: { block, text }, saved: null, failed: false });
    },
    type(text: string) {
      if (!state.session) return;
      set({ session: { ...state.session, text }, saved: null });
      clearTimeout(timer);
      timer = setTimeout(() => void save(), SAVE_AFTER_MS);
      tell();
      // A close that was held for a save that failed has dropped the mark.
      if (state.failed) ports.pending(true);
    },
    /** Saves what is typed now. */
    flush: storeAll,
    /** Saves and leaves the field; a text that could not be saved stays in it. */
    async close() {
      const block = state.session?.block;
      if (!(await storeAll())) return false;
      if (state.session?.block === block) end();
      return true;
    },
    /** Leaves the field with the paragraph as it was before the typing. */
    cancel() {
      clearTimeout(timer);
      const block = state.session?.block;
      if (block === undefined) return tail;
      const before = baseline;
      end();
      return enqueue(async () => {
        await store(() => {
          const now = new Map(phrasesOf(before.map((p) => p.id)).map((p) => [p.id, p.text]));
          return before
            .filter((p) => now.get(p.id) !== p.text)
            .map((p) => ({ phraseId: p.id, text: p.text }));
        }, block);
        set({ saved: null });
      });
    },
    /** Saves and leaves the field, then gives the text its speakers; `false` when
     * either did not go through. */
    applySeparation(separationId: number) {
      return change((id, revision) => ports.applySeparation(id, revision, separationId));
    },
    /** The same for a change of the speakers by hand (card 157). */
    speakerOp(op: SpeakerOp) {
      return change((id, revision) => ports.op(id, revision, op));
    },
    /** Card 155: "Replace all"; one change, one undo. */
    replaceAll(op: Omit<ReplaceAllOp, "kind">) {
      return change((id, revision) => ports.op(id, revision, { kind: "replaceAll", ...op }));
    },
    /** Card 159: "Restore" of a version; the present text is kept as a version first. */
    restoreVersion(version: VersionRef) {
      return change((id, revision) => ports.op(id, revision, { kind: "restoreVersion", version }));
    },
    /** Card 155: "Replace" of one match; the new texts of the phrases it is in. */
    replaceTexts(texts: PhraseText[]) {
      return change((id, revision) => ports.apply(id, revision, texts));
    },
    undo: () => step("undo"),
    redo: () => step("redo"),
    /** When everything asked for so far is done. */
    settled: () => tail,
  };
}

// --- The editors of the window. ---

const call = async <T>(command: string, args: Record<string, unknown>) => {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(command, args);
};

const editors = new Map<string, Editor>();
let reported = false;

function report() {
  const pending = [...editors.values()].some((editor) => editor.busy());
  if (pending === reported) return;
  reported = pending;
  void call("record_edits_pending", { pending }).catch(() => {});
}

const rust: EditPorts = {
  apply: (recordId, baseRevision, texts) =>
    call("apply_record_op", { recordId, baseRevision, op: { kind: "setTexts", texts } }),
  applySeparation: (recordId, baseRevision, separationId) =>
    call("apply_record_op", {
      recordId,
      baseRevision,
      op: { kind: "applySeparation", separationId },
    }),
  op: (recordId, baseRevision, op) => call("apply_record_op", { recordId, baseRevision, op }),
  undo: (recordId) => call("undo_record", { recordId }),
  redo: (recordId) => call("redo_record", { recordId }),
  read: (recordId) => call("read_record", { recordId }),
  pending: report,
};

/** Saves everything typed; `false` when something could not be saved. */
export async function flushAllEdits() {
  const done = await Promise.all([...editors.values()].map((editor) => editor.flush()));
  return done.every(Boolean);
}

editing.settle = () => Promise.all([...editors.values()].map((editor) => editor.settled()));
editing.store = (recordId) => {
  const editor = editors.get(recordId);
  return editor?.busy() ? editor.flush() : null;
};

/** What a held close could not save is put on the screen. */
function showHeld() {
  const edits = [...editors.values()].flatMap((editor) => {
    const { doc, session } = editor.snapshot();
    return session && editor.unsaved() ? [{ title: doc.title, text: session.text }] : [];
  });
  heldClose.set(edits.length ? { edits, retry, keep } : null);
}

async function retry() {
  await flushAllEdits();
  showHeld();
}

/** The message is put away: the next close is held, and says it, again. */
function keep() {
  heldClose.set(null);
  reported = false;
  report();
}

let listening = false;

/** The window is closing: Rust waits for what is typed to be stored. */
function answerClose() {
  if (listening) return;
  listening = true;
  void import("@tauri-apps/api/event")
    .then(({ listen }) =>
      listen("flush-edits", async () => {
        const saved = await flushAllEdits();
        // Rust has let go of the mark either way: the next key sets it anew.
        reported = false;
        if (!saved) showHeld();
        await call("record_edits_flushed", { saved });
      }),
    )
    .catch(() => {
      listening = false;
    });
}

/** The one editor of a record, for as long as there is something of it to do. */
export function editorFor(doc: RecordDoc): Editor {
  answerClose();
  let editor = editors.get(doc.id);
  if (!editor) {
    editor = createEditor(doc, rust);
    editors.set(doc.id, editor);
  }
  editor.adopt(doc);
  return editor;
}

/** The screen of the record is left: what is typed is saved, then it is dropped. */
export function leaveEditor(editor: Editor) {
  void editor.close().then(async () => {
    await editor.settled();
    const id = editor.snapshot().doc.id;
    if (!editor.listened() && !editor.busy() && editors.get(id) === editor) editors.delete(id);
  });
}
