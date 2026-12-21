/**
 * Key frames of a record's video (card 166): the state of "Show key frames" and
 * the strip of pictures under a paragraph. Rust makes the pictures (ffmpeg, one
 * per scene change); here they are asked for, shown, and pressed.
 */
import { convertFileSrc } from "@tauri-apps/api/core";
import { type ReactNode, useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  cancelKeyFrames,
  type KeyFrame,
  makeKeyFrames,
  readKeyFrames,
} from "../../lib/record/frames";
import { clock } from "../../lib/record/layout";

/** The reason of a refusal or failure of Rust, without its code word. */
const reasonOf = (text: string) => text.replace(/^record-[a-z-]+:\s*/, "");

export type KeyFramesState = {
  /** The record has a video the frames can be made from. */
  hasVideo: boolean;
  frames: KeyFrame[];
  /** The frames are shown under the paragraphs. */
  shown: boolean;
  busy: boolean;
  /** Why the last try failed. */
  error: string | null;
  /** The last try found no scene change. */
  empty: boolean;
  /** "Show key frames": the ones kept are shown, else they are made. */
  show(): void;
  hide(): void;
  cancel(): void;
};

export function useKeyFrames(recordId: string): KeyFramesState {
  const { t } = useTranslation("shell");
  const [state, setState] = useState({
    hasVideo: false,
    frames: [] as KeyFrame[],
    shown: false,
    busy: false,
    error: null as string | null,
    empty: false,
  });
  // The work of a record that was left, or called off, must not land.
  const turn = useRef(0);
  const busy = useRef(false);

  useEffect(() => {
    const mine = ++turn.current;
    void readKeyFrames(recordId).then((found) => {
      if (mine !== turn.current) return;
      setState((now) => ({
        ...now,
        hasVideo: found.hasVideo,
        frames: found.frames,
        shown: found.frames.length > 0,
      }));
    });
    return () => {
      turn.current += 1;
      if (busy.current) {
        busy.current = false;
        void cancelKeyFrames(recordId);
      }
    };
  }, [recordId]);

  const cancel = useCallback(() => {
    if (!busy.current) return;
    busy.current = false;
    turn.current += 1;
    void cancelKeyFrames(recordId);
    setState((now) => ({ ...now, busy: false }));
  }, [recordId]);

  const show = useCallback(() => {
    if (busy.current) return;
    if (state.frames.length) {
      setState((now) => ({ ...now, shown: true, empty: false, error: null }));
      return;
    }
    const mine = ++turn.current;
    busy.current = true;
    setState((now) => ({ ...now, busy: true, error: null, empty: false }));
    makeKeyFrames(recordId).then(
      (made) => {
        if (mine !== turn.current) return;
        busy.current = false;
        setState((now) => ({
          ...now,
          busy: false,
          frames: made.frames,
          shown: made.frames.length > 0,
          empty: made.frames.length === 0,
        }));
      },
      (error: unknown) => {
        if (mine !== turn.current) return;
        busy.current = false;
        const text = error instanceof Error ? error.message : String(error);
        setState((now) => ({
          ...now,
          busy: false,
          error: text.startsWith("record-no-video")
            ? t("frames.no_video")
            : t("frames.failed", { reason: reasonOf(text) }),
        }));
      },
    );
  }, [recordId, state.frames.length, t]);

  const hide = useCallback(() => setState((now) => ({ ...now, shown: false })), []);

  return { ...state, show, hide, cancel };
}

/** While the frames are made: said on the bar, with the way to stop (not in a menu: it must stay in sight). */
export function KeyFramesBusy({ frames }: { frames: KeyFramesState }): ReactNode {
  const { t } = useTranslation("shell");
  if (!frames.hasVideo || !frames.busy) return null;
  return (
    <>
      <span className="rt-count" role="status">
        {t("frames.making")}
      </span>
      <button type="button" onClick={frames.cancel}>
        {t("frames.cancel")}
      </button>
    </>
  );
}

/** The item of the "⋯" menu that shows or hides the frames, or starts making them. */
export function KeyFramesItem({
  frames,
  onPress,
}: {
  frames: KeyFramesState;
  onPress: () => void;
}): ReactNode {
  const { t } = useTranslation("shell");
  if (!frames.hasVideo || frames.busy) return null;
  const shown = frames.shown && frames.frames.length > 0;
  return (
    <button
      type="button"
      aria-pressed={shown}
      onClick={() => {
        onPress();
        if (shown) frames.hide();
        else frames.show();
      }}
    >
      {t(shown ? "frames.hide" : "frames.show")}
    </button>
  );
}

/** What went wrong, or that there is nothing to show, above the text. */
export function KeyFramesNote({ frames }: { frames: KeyFramesState }): ReactNode {
  const { t } = useTranslation("shell");
  if (frames.error) {
    return (
      <p className="record-note record-partial" role="alert">
        {frames.error}
      </p>
    );
  }
  if (frames.empty) {
    return (
      <p className="record-note" role="status">
        {t("frames.none")}
      </p>
    );
  }
  return null;
}

/** The pictures of one paragraph; a press goes to the time of the picture. */
export function FrameStrip({
  frames,
  soundStartMs,
  onFrame,
  disabled,
}: {
  frames: KeyFrame[];
  soundStartMs: number;
  onFrame(frame: KeyFrame): void;
  /** There is no player to go to. */
  disabled: boolean;
}) {
  const { t } = useTranslation("shell");
  return (
    <div className="rt-frames" role="group" aria-label={t("frames.strip")}>
      {frames.map((frame) => (
        <button
          key={frame.ms}
          type="button"
          className="rt-frame"
          disabled={disabled}
          aria-label={t("frames.frame_at", { time: clock(Math.max(0, frame.ms - soundStartMs)) })}
          onClick={() => onFrame(frame)}
        >
          <img src={convertFileSrc(frame.path)} alt="" loading="lazy" decoding="async" />
        </button>
      ))}
    </div>
  );
}
