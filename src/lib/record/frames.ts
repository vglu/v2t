/** Key frames of a record's video (card 166), as `record_key_frames` sends them. */

/** `ms` is the time in the video file, as the file's clock counts it. */
export type KeyFrame = { ms: number; path: string };

export type KeyFrames = {
  /** The record has a video the frames can be made from. */
  hasVideo: boolean;
  frames: KeyFrame[];
};

const call = async <T>(command: string, args: Record<string, unknown>) => {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(command, args);
};

/** The frames a record has and whether it has a video. Never fails: a record
 * that cannot be asked has neither. */
export async function readKeyFrames(recordId: string): Promise<KeyFrames> {
  try {
    const found = await call<KeyFrames | null>("record_key_frames", { recordId });
    return { hasVideo: Boolean(found?.hasVideo), frames: found?.frames ?? [] };
  } catch {
    return { hasVideo: false, frames: [] };
  }
}

/** "Show key frames": Rust makes the frames of the video; rejects with the reason. */
export async function makeKeyFrames(recordId: string): Promise<KeyFrames> {
  const made = await call<KeyFrames | null>("extract_record_frames", { recordId });
  return { hasVideo: true, frames: made?.frames ?? [] };
}

/** The work is not wanted any more (the button, or the record was left). */
export function cancelKeyFrames(recordId: string) {
  return call<void>("cancel_record_frames", { recordId }).catch(() => {});
}

/** Where the player goes for a frame: seconds on the recording's clock, which
 * starts at the first sound, `soundStartMs` after the file's own start. */
export const frameSeconds = (frame: KeyFrame, soundStartMs: number) =>
  Math.max(0, (frame.ms - soundStartMs) / 1000);

/**
 * The paragraph each frame belongs to, by the place in `starts` (the start and
 * end of each paragraph, `null` for one without times): the paragraph whose
 * interval holds the frame's time, else the one that starts nearest to it. A
 * frame before the first paragraph belongs to the first. Paragraphs without
 * times get none; with no timed paragraph at all there is nowhere to put them.
 */
export function framesByParagraph(
  paragraphs: ReadonlyArray<{ startMs: number | null; endMs: number | null }>,
  frames: readonly KeyFrame[],
  soundStartMs: number,
): Map<number, KeyFrame[]> {
  const timed = paragraphs.flatMap((p, index) =>
    p.startMs === null ? [] : [{ index, start: p.startMs, end: p.endMs }],
  );
  const out = new Map<number, KeyFrame[]>();
  if (!timed.length) return out;
  for (const frame of [...frames].sort((a, b) => a.ms - b.ms)) {
    const at = frame.ms - soundStartMs;
    // The last paragraph that has started by then.
    let low = 0;
    let high = timed.length;
    while (low < high) {
      const middle = (low + high) >> 1;
      if (timed[middle].start <= at) low = middle + 1;
      else high = middle;
    }
    const before = low ? timed[low - 1] : undefined;
    const after = timed[low];
    let own = before ?? after;
    if (before && after && !(before.end !== null && at < before.end)) {
      // In a gap: the nearer start wins, the earlier one on a tie.
      own = after.start - at < at - before.start ? after : before;
    }
    const list = out.get(own.index);
    if (list) list.push(frame);
    else out.set(own.index, [frame]);
  }
  return out;
}
