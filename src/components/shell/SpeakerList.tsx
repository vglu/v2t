/**
 * Card 157: who spoke, with a name to give, a voice to listen to and a place to merge into.
 * A name or a merge is one change of the record, taken back by one undo.
 */
import { type KeyboardEvent, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { SpeakerOp } from "../../lib/record/edits";
import type { Clip } from "../../lib/record/speakerEdit";
import type { Lane } from "../../lib/record/layout";
import type { RecordDoc } from "../../lib/record/record";
import { SpeakerSplit } from "./SpeakerSplit";

type Props = {
  doc: RecordDoc;
  lanes: Lane[];
  /** The name a speaker has on the screen, and its colour. */
  speakers: Map<number, { name: string; tone: number }>;
  /** Plays the speaker's clips; `undefined`: there is nothing to play. */
  onListen: ((speakerId: number) => void) | undefined;
  /** The speaker has a phrase with times to play. */
  canListen: (speakerId: number) => boolean;
  onOp: (op: SpeakerOp) => void;
  /** Card 158: waits until what was typed is stored. */
  settle?: () => Promise<unknown>;
  /** Card 158: plays the phrases that are offered to a new speaker. */
  onListenClips?: (clips: Clip[]) => void;
};

export function SpeakerList({ doc, lanes, speakers, onListen, canListen, onOp, settle, onListenClips }: Props) {
  const { t } = useTranslation("shell");
  const [renaming, setRenaming] = useState<number | null>(null);
  const [draft, setDraft] = useState("");
  // Enter and the blur that follows it are one answer.
  const answered = useRef(false);

  function begin(id: number) {
    answered.current = false;
    setDraft(doc.speakers.find((s) => s.id === id)?.name ?? "");
    setRenaming(id);
  }

  function finish(id: number, keep: boolean) {
    if (answered.current) return;
    answered.current = true;
    setRenaming(null);
    if (!keep) return;
    const name = draft.trim();
    const before = doc.speakers.find((s) => s.id === id)?.name ?? null;
    // An empty name gives the number back; the same name is no change.
    if ((name || null) !== before) onOp({ kind: "renameSpeaker", speakerId: id, name: name || null });
  }

  function onKey(event: KeyboardEvent<HTMLInputElement>, id: number) {
    if (event.key === "Enter") {
      event.preventDefault();
      finish(id, true);
    } else if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      finish(id, false);
    }
  }

  return (
    <ul>
      {lanes.map((lane) => {
        const speaker = speakers.get(lane.speaker)!;
        const others = doc.speakers.filter((s) => s.id !== lane.speaker);
        return (
          <li key={lane.speaker} className={`rt-tone-${speaker.tone}`}>
            <div className="rt-lane">
              {renaming === lane.speaker ? (
                <input
                  className="rt-rename"
                  autoFocus
                  aria-label={t("speaker_edit.name_field", { name: speaker.name })}
                  placeholder={t("transcript.speaker", {
                    n: doc.speakers.find((s) => s.id === lane.speaker)?.ordinal,
                  })}
                  maxLength={100}
                  value={draft}
                  onChange={(event) => setDraft(event.target.value)}
                  onKeyDown={(event) => onKey(event, lane.speaker)}
                  onBlur={() => finish(lane.speaker, true)}
                />
              ) : (
                <span className="rt-name" title={speaker.name}>
                  {speaker.name}
                </span>
              )}
              <span className="rt-strip" aria-hidden="true">
                {lane.parts.map((part) => (
                  <i key={part.left} style={{ left: `${part.left}%`, width: `${part.width}%` }} />
                ))}
              </span>
              <span className="rt-share">{lane.share}%</span>
            </div>
            <div className="rt-lane-tools">
              {onListen && canListen(lane.speaker) ? (
                <button
                  type="button"
                  aria-label={t("speaker_edit.listen_aria", { name: speaker.name })}
                  onClick={() => onListen(lane.speaker)}
                >
                  {t("speaker_edit.listen")}
                </button>
              ) : null}
              <button
                type="button"
                aria-label={t("speaker_edit.rename_aria", { name: speaker.name })}
                onClick={() => begin(lane.speaker)}
              >
                {t("speaker_edit.rename")}
              </button>
              {others.length ? (
                <select
                  value=""
                  aria-label={t("speaker_edit.merge_aria", { name: speaker.name })}
                  onChange={(event) => {
                    const into = Number(event.target.value);
                    if (into) onOp({ kind: "mergeSpeakers", from: lane.speaker, into });
                  }}
                >
                  <option value="">{t("speaker_edit.merge")}</option>
                  {others.map((other) => (
                    <option key={other.id} value={other.id}>
                      {speakers.get(other.id)?.name}
                    </option>
                  ))}
                </select>
              ) : null}
            </div>
            <SpeakerSplit
              doc={doc}
              speakerId={lane.speaker}
              name={speaker.name}
              settle={settle}
              onListen={onListenClips}
              onMove={(phrases) =>
                onOp({ kind: "assignSpeaker", phrases, to: { kind: "new" } })
              }
            />
          </li>
        );
      })}
    </ul>
  );
}
