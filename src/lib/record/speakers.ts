/**
 * Card 156: the separations the window has asked for. Held outside the screen: a run takes
 * minutes, and the record may be left meanwhile. Rust does the work and keeps its result; the
 * result is applied to the text here, after what was typed is stored.
 */
import { editorFor, leaveEditor } from "./edits";
import type { RecordDoc } from "./record";

export type Run =
  | { phase: "running"; percent: number }
  /** The result is being put into the text: a matter of moments, and not to be stopped. */
  | { phase: "applying" }
  /** `code` is the first word of Rust's message. */
  | { phase: "failed"; code: string }
  | { phase: "done"; count: number };

const runs = new Map<string, Run>();
const listeners = new Set<() => void>();
/** Records whose run was told to stop. Rust may have stored its result already. */
const stopped = new Set<string>();

/** Card 214: records the summary mode has already tried to tell apart by itself. Once, not again. */
export const autoTried = new Set<string>();

const busy = (recordId: string) => {
  const phase = runs.get(recordId)?.phase;
  return phase === "running" || phase === "applying";
};

function set(recordId: string, run: Run | null) {
  if (run) runs.set(recordId, run);
  else runs.delete(recordId);
  for (const listener of [...listeners]) listener();
}

export const speakerRuns = {
  subscribe(listener: () => void) {
    listeners.add(listener);
    return () => {
      listeners.delete(listener);
    };
  },
  get: (recordId: string) => runs.get(recordId),
  /** Puts away what the last run said. */
  forget(recordId: string) {
    if (!busy(recordId)) set(recordId, null);
  },
};

export async function separateSpeakers(doc: RecordDoc, speakers: number | null) {
  const recordId = doc.id;
  if (busy(recordId)) return;
  stopped.delete(recordId);
  set(recordId, { phase: "running", percent: 0 });
  let unlisten: (() => void) | undefined;
  try {
    const [{ invoke }, { listen }] = await Promise.all([
      import("@tauri-apps/api/core"),
      import("@tauri-apps/api/event"),
    ]);
    unlisten = await listen<{ recordId: string; percent: number }>("speakers-progress", (event) => {
      if (event.payload.recordId !== recordId) return;
      set(recordId, { phase: "running", percent: Math.round(event.payload.percent) });
    });
    // Stop before Rust was asked: it would not know of it.
    if (stopped.has(recordId)) return set(recordId, null);
    const separationId = await invoke<number>("separate_speakers", { recordId, speakers });
    // Stop that came too late for Rust: the stored result stays unused.
    if (stopped.has(recordId)) return set(recordId, null);
    set(recordId, { phase: "applying" });
    const editor = editorFor(doc);
    const applied = await editor.applySeparation(separationId);
    const count = editor.snapshot().doc.speakers.length;
    if (!editor.listened()) leaveEditor(editor);
    set(recordId, applied ? { phase: "done", count } : { phase: "failed", code: "speakers-failed" });
  } catch (e) {
    const code = String(e instanceof Error ? e.message : e).split(":")[0];
    set(recordId, code === "speakers-cancelled" ? null : { phase: "failed", code });
  } finally {
    unlisten?.();
  }
}

export async function stopSeparation(recordId: string) {
  if (runs.get(recordId)?.phase !== "running") return;
  stopped.add(recordId);
  const { invoke } = await import("@tauri-apps/api/core");
  await invoke("cancel_speaker_separation", { recordId }).catch(() => {});
}
