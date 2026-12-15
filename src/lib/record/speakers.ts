/**
 * Card 156: the separations the window has asked for. Held outside the screen: a run takes
 * minutes, and the record may be left meanwhile. Rust does the work and keeps its result; the
 * result is applied to the text here, after what was typed is stored.
 */
import { editorFor, leaveEditor } from "./edits";
import type { RecordDoc } from "./record";

export type Run =
  | { phase: "running"; percent: number }
  /** `code` is the first word of Rust's message. */
  | { phase: "failed"; code: string }
  | { phase: "done"; count: number };

const runs = new Map<string, Run>();
const listeners = new Set<() => void>();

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
    if (runs.get(recordId)?.phase !== "running") set(recordId, null);
  },
};

export async function separateSpeakers(doc: RecordDoc, speakers: number | null) {
  const recordId = doc.id;
  if (runs.get(recordId)?.phase === "running") return;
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
    const separationId = await invoke<number>("separate_speakers", { recordId, speakers });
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
  const { invoke } = await import("@tauri-apps/api/core");
  await invoke("cancel_speaker_separation", { recordId }).catch(() => {});
}
