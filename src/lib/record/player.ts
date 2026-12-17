/**
 * The state of the player of one record (card 151): a small store over the
 * media element, so that each part of the screen redraws only for what it shows.
 */
import type { RecordPhrase } from "./record";

/** A pressed phrase is heard from a little before it. */
export const LEAD_SECONDS = 0.5;

export const RATES = [0.5, 0.75, 1, 1.25, 1.5, 1.75, 2];
const RATE_KEY = "v2t.player.rate";

function storedRate() {
  try {
    const rate = Number(localStorage.getItem(RATE_KEY));
    return RATES.includes(rate) ? rate : 1;
  } catch {
    return 1;
  }
}

export const seekTarget = (startMs: number) => Math.max(0, startMs / 1000 - LEAD_SECONDS);

type Start = { id: number; ms: number };

/** The last phrase that has started by `ms`; `null` before the first. */
function startedBy(starts: Start[], ms: number): number | null {
  let low = 0;
  let high = starts.length;
  while (low < high) {
    const middle = (low + high) >> 1;
    if (starts[middle].ms <= ms) low = middle + 1;
    else high = middle;
  }
  return low ? starts[low - 1].id : null;
}

export type Player = ReturnType<typeof createPlayer>;

const startsOf = (phrases: readonly RecordPhrase[]): Start[] =>
  phrases
    .flatMap(({ id, startMs }) => (startMs === null ? [] : [{ id, ms: startMs }]))
    .sort((a, b) => a.ms - b.ms);

export function createPlayer(phrases: readonly RecordPhrase[]) {
  let starts = startsOf(phrases);
  const listeners = new Set<() => void>();
  let element: HTMLMediaElement | null = null;
  let rate = storedRate();
  // Where the sound starts on the file's clock. Everything told and asked here
  // counts from the first sound, as the phrase times do.
  let start = 0;
  // Then the element's duration cannot be trusted: WebView2 gives an MKV's end
  // on its clock, but an MP4's length alone. `length` is the recording's.
  let length = 0;
  const late = () => start > 0 && length > 0;
  const at = (media: HTMLMediaElement) => Math.max(0, media.currentTime - start);
  // Nothing is marked before the sound was asked for.
  let used = false;
  // A pressed phrase stays marked while the sound before it plays.
  let pressed: Start | null = null;
  let now: number | null = null;
  // The source taken from an element that left, to give back if it returns
  // (React's StrictMode takes a ref away and gives it again).
  const taken = new WeakMap<HTMLMediaElement, string>();

  // Card 157: phrases heard one after the other ("Listen" of a speaker).
  let clips: Array<{ id: number; startMs: number; endMs: number }> | null = null;
  let clipAt = 0;

  /** At the end of a clip: the next one, or the end of the listening. */
  function stepClips() {
    if (!clips || !element) return;
    if (element.paused) {
      clips = null;
      return;
    }
    const clip = clips[clipAt];
    if (at(element) * 1000 < clip.endMs) return;
    clipAt += 1;
    const next = clips[clipAt];
    if (!next) {
      clips = null;
      element.pause();
      return;
    }
    seek(seekTarget(next.startMs), { id: next.id, ms: next.startMs });
  }

  function update() {
    stepClips();
    let next: number | null = null;
    if (element && used) {
      const ms = at(element) * 1000;
      if (pressed && (ms >= pressed.ms || ms < pressed.ms - LEAD_SECONDS * 1000 - 50)) {
        pressed = null;
      }
      // A time read back may be a hair short of the one set.
      next = pressed ? pressed.id : startedBy(starts, ms + 1);
    }
    now = next;
    for (const listener of [...listeners]) listener();
  }

  function play() {
    used = true;
    // A refusal shows as the error of the element, or as nothing playing.
    void element?.play()?.catch(() => {});
  }

  /** `phrase` is marked from the start, though its sound may not be there yet. */
  function seek(seconds: number, phrase: Start | null = null) {
    if (!element) return;
    used = true;
    pressed = phrase;
    const known = element.duration > 0 ? element.duration : Infinity;
    const end = late() ? Math.max(known, start + length) : known;
    element.currentTime = Math.min(end, start + Math.max(0, seconds));
    update();
  }

  const EVENTS = ["timeupdate", "seeked", "play", "pause", "ended", "durationchange", "ratechange"];
  const onPlay = () => {
    used = true;
  };

  return {
    subscribe(listener: () => void) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
    /** The id of the phrase being heard. */
    phrase: () => now,
    time: () => (element ? at(element) : 0),
    playing: () => element !== null && !element.paused,
    duration: () => {
      if (late()) return length;
      return element && Number.isFinite(element.duration)
        ? Math.max(0, element.duration - start)
        : 0;
    },
    rate: () => rate,
    /** A phrase was cut or joined: what is heard is told by the new ones. */
    setPhrases(next: readonly RecordPhrase[]) {
      starts = startsOf(next);
      update();
    },
    /** For the file about to be played: where its sound starts, 0 for one whose
     * clock starts with it, and how long the recording is, 0 if not known. */
    setSoundStart(seconds: number, lengthSeconds: number) {
      start = seconds;
      length = lengthSeconds;
      update();
    },
    /** A ref of the media element. */
    attach(next: HTMLMediaElement | null) {
      if (!next) return;
      element = next;
      const source = taken.get(next);
      if (source && !next.getAttribute("src")) next.setAttribute("src", source);
      next.defaultPlaybackRate = rate;
      next.playbackRate = rate;
      next.addEventListener("play", onPlay);
      for (const name of EVENTS) next.addEventListener(name, update);
      update();
      return () => {
        next.pause();
        next.removeEventListener("play", onPlay);
        for (const name of EVENTS) next.removeEventListener(name, update);
        // An element that left the screen must not keep its file open.
        const source = next.getAttribute("src");
        if (source) {
          taken.set(next, source);
          next.removeAttribute("src");
          next.load();
        }
        if (element === next) element = null;
        update();
      };
    },
    seek(seconds: number) {
      clips = null;
      seek(seconds);
    },
    skip(seconds: number) {
      clips = null;
      if (element) seek(at(element) + seconds);
    },
    /** Plays the clips one after the other, then stops; any other press on the
     * player ends it. Returns how to take it back. */
    playClips(list: ReadonlyArray<{ id: number; startMs: number; endMs: number }>) {
      if (!element || !list.length) return () => {};
      const from = at(element);
      const paused = element.paused;
      seek(seekTarget(list[0].startMs), { id: list[0].id, ms: list[0].startMs });
      play();
      clips = [...list];
      clipAt = 0;
      return () => {
        clips = null;
        seek(from);
        if (paused) element?.pause();
      };
    },
    /** Plays the phrase that starts at `startMs`; returns how to take that back. */
    playPhrase(id: number, startMs: number) {
      if (!element) return () => {};
      clips = null;
      const from = at(element);
      const paused = element.paused;
      seek(seekTarget(startMs), { id, ms: startMs });
      play();
      return () => {
        seek(from);
        if (paused) element?.pause();
      };
    },
    toggle() {
      if (!element) return;
      clips = null;
      if (element.paused) play();
      else element.pause();
    },
    setRate(next: number) {
      rate = next;
      try {
        localStorage.setItem(RATE_KEY, String(next));
      } catch {
        // The choice then lasts until the screen is left.
      }
      if (element) {
        element.defaultPlaybackRate = next;
        element.playbackRate = next;
      }
      update();
    },
  };
}
