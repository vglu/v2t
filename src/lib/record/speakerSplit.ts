/**
 * Card 158: the offers of "Try to split this speaker in two". Held outside the screen, like the
 * runs of card 156: a run takes minutes and the record may be left meanwhile. Rust listens to the
 * record's own sound on this computer and answers with the phrases that sound like another
 * voice; nothing is stored or changed until the person agrees.
 */
export type Split =
  | { phase: "running"; speakerId: number; percent: number }
  /** `code` is the first word of Rust's message. */
  | { phase: "failed"; speakerId: number; code: string }
  | { phase: "offer"; speakerId: number; phrases: number[] };

const splits = new Map<string, Split>();
const listeners = new Set<() => void>();
const stopped = new Set<string>();

function set(recordId: string, split: Split | null) {
  if (split) splits.set(recordId, split);
  else splits.delete(recordId);
  for (const listener of [...listeners]) listener();
}

export const speakerSplits = {
  subscribe(listener: () => void) {
    listeners.add(listener);
    return () => {
      listeners.delete(listener);
    };
  },
  get: (recordId: string) => splits.get(recordId),
  /** Puts away what the last run said (not a run that goes on). */
  forget(recordId: string) {
    if (splits.get(recordId)?.phase !== "running") set(recordId, null);
  },
};

/** `settle` waits until what was typed is stored: Rust reads the stored record. */
export async function proposeSplit(recordId: string, speakerId: number, settle?: () => Promise<unknown>) {
  if (splits.get(recordId)?.phase === "running") return;
  stopped.delete(recordId);
  set(recordId, { phase: "running", speakerId, percent: 0 });
  let unlisten: (() => void) | undefined;
  try {
    await settle?.();
    const [{ invoke }, { listen }] = await Promise.all([
      import("@tauri-apps/api/core"),
      import("@tauri-apps/api/event"),
    ]);
    unlisten = await listen<{ recordId: string; percent: number }>("speaker-split-progress", (event) => {
      if (event.payload.recordId !== recordId) return;
      set(recordId, { phase: "running", speakerId, percent: Math.round(event.payload.percent) });
    });
    if (stopped.has(recordId)) return set(recordId, null);
    const phrases = await invoke<number[]>("propose_speaker_split", { recordId, speakerId });
    if (stopped.has(recordId)) return set(recordId, null);
    set(recordId, { phase: "offer", speakerId, phrases });
  } catch (e) {
    const code = String(e instanceof Error ? e.message : e).split(":")[0];
    set(recordId, code === "speakers-cancelled" ? null : { phase: "failed", speakerId, code });
  } finally {
    unlisten?.();
  }
}

export async function stopSplit(recordId: string) {
  if (splits.get(recordId)?.phase !== "running") return;
  stopped.add(recordId);
  const { invoke } = await import("@tauri-apps/api/core");
  await invoke("cancel_speaker_separation", { recordId }).catch(() => {});
}
