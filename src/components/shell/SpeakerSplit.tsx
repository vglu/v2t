/**
 * Card 158: "Try to split this speaker in two" for one speaker. A run, then an offer: how many
 * paragraphs look like a different voice, a way to hear some of them, and the one question.
 * Agreeing gives those phrases to a new speaker (card 157's operation, with its version).
 */
import { useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";
import {
  canSplit,
  type Clip,
  offerClips,
  offeredParagraphs,
  stillOffered,
} from "../../lib/record/speakerEdit";
import type { RecordDoc } from "../../lib/record/record";
import { proposeSplit, speakerSplits, stopSplit } from "../../lib/record/speakerSplit";

type Props = {
  doc: RecordDoc;
  speakerId: number;
  name: string;
  /** Waits until what was typed is stored. */
  settle?: () => Promise<unknown>;
  /** Plays the clips; `undefined`: there is nothing to play. */
  onListen: ((clips: Clip[]) => void) | undefined;
  /** The person agreed: these phrases go to a new speaker. */
  onMove: (phrases: number[]) => void;
};

function messageOf(code: string) {
  switch (code) {
    case "split-one-voice":
      return "speaker_split.one_voice";
    case "split-too-few":
      return "speaker_split.too_few";
    case "speakers-no-audio":
      return "speaker_split.no_audio";
    case "speakers-busy":
      return "speaker_split.busy";
    case "speakers-not-installed":
      return "speaker_split.not_installed";
    default:
      return "speaker_split.failed";
  }
}

export function SpeakerSplit({ doc, speakerId, name, settle, onListen, onMove }: Props) {
  const { t } = useTranslation("shell");
  const own = useSyncExternalStore(speakerSplits.subscribe, () => speakerSplits.get(doc.id));
  const split = own?.speakerId === speakerId ? own : undefined;
  // Another speaker's run is going: this one waits.
  const elsewhere = own?.phase === "running" && own.speakerId !== speakerId;

  if (split?.phase === "running") {
    const percent = split.percent > 0 ? split.percent : undefined;
    return (
      <div className="rt-split">
        <p role="status">
          {percent === undefined ? t("speaker_split.preparing") : t("speaker_split.running", { percent })}
        </p>
        <progress aria-label={t("speaker_split.start_aria", { name })} max={100} value={percent} />
        <button type="button" onClick={() => void stopSplit(doc.id)}>
          {t("speaker_split.stop")}
        </button>
      </div>
    );
  }

  if (split?.phase === "offer") {
    const phrases = stillOffered(doc, speakerId, split.phrases);
    const count = offeredParagraphs(doc, phrases);
    if (!phrases.length) return null;
    const clips = offerClips(doc, phrases);
    return (
      <div className="rt-split" role="group" aria-label={t("speaker_split.start_aria", { name })}>
        <p>{t("speaker_split.proposal", { count })}</p>
        {onListen && clips.length ? (
          <button type="button" aria-label={t("speaker_split.listen_aria")} onClick={() => onListen(clips)}>
            {t("speaker_split.listen")}
          </button>
        ) : null}
        <button
          type="button"
          onClick={() => {
            speakerSplits.forget(doc.id);
            onMove(phrases);
          }}
        >
          {t("speaker_split.move")}
        </button>
        <button type="button" onClick={() => speakerSplits.forget(doc.id)}>
          {t("speaker_split.dismiss")}
        </button>
      </div>
    );
  }

  const code = split?.phase === "failed" ? split.code : null;
  return (
    <div className="rt-split">
      {canSplit(doc, speakerId) ? (
        <button
          type="button"
          disabled={elsewhere}
          aria-label={t("speaker_split.start_aria", { name })}
          onClick={() => void proposeSplit(doc.id, speakerId, settle)}
        >
          {t("speaker_split.start")}
        </button>
      ) : null}
      {code ? <p role="alert">{t(messageOf(code))}</p> : null}
    </div>
  );
}
