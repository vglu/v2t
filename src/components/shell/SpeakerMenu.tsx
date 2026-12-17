/**
 * Card 157: "Change speaker" of a paragraph, or of the paragraphs that are selected: to whom,
 * and over which paragraphs (only this one, or from here to the next change of speaker).
 */
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { RecordDoc } from "../../lib/record/record";
import { paragraphsOf, type Scope } from "../../lib/record/speakerEdit";

type Props = {
  doc: RecordDoc;
  /** The paragraph the menu belongs to, by its place in the text. */
  index: number;
  /** The paragraphs that are selected; when this one is among them they are the target. */
  selected: number[];
  names: Map<number, { name: string; tone: number }>;
  onGive: (to: { speakerId: number } | "new", paragraphs: number[]) => void;
  onClose: () => void;
};

export function SpeakerMenu({ doc, index, selected, names, onGive, onClose }: Props) {
  const { t } = useTranslation("shell");
  const [scope, setScope] = useState<Scope>("paragraph");
  const first = useRef<HTMLInputElement>(null);
  useEffect(() => first.current?.focus({ preventScroll: true }), []);
  const own = selected.includes(index) && selected.length > 1;
  const target = own ? selected : paragraphsOf(doc, index, scope);

  return (
    <div
      className="rt-speaker-menu"
      role="group"
      aria-label={t("speaker_edit.change")}
      onKeyDown={(event) => {
        if (event.key === "Escape") {
          event.preventDefault();
          event.stopPropagation();
          onClose();
        }
      }}
    >
      {own ? (
        <p>{t("speaker_edit.scope_selected", { count: selected.length })}</p>
      ) : (
        <fieldset>
          <legend>{t("speaker_edit.scope")}</legend>
          {(["paragraph", "run"] as const).map((value) => (
            <label key={value}>
              <input
                ref={value === "paragraph" ? first : undefined}
                type="radio"
                name={`scope-${index}`}
                checked={scope === value}
                onChange={() => setScope(value)}
              />{" "}
              {t(`speaker_edit.scope_${value}`)}
            </label>
          ))}
        </fieldset>
      )}
      <div className="rt-speaker-pick">
        {doc.speakers.map((speaker) => (
          <button
            key={speaker.id}
            type="button"
            className={`rt-tone-${names.get(speaker.id)?.tone ?? 0}`}
            onClick={() => onGive({ speakerId: speaker.id }, target)}
          >
            {names.get(speaker.id)?.name}
          </button>
        ))}
        <button type="button" onClick={() => onGive("new", target)}>
          {t("speaker_edit.new")}
        </button>
        <button type="button" onClick={onClose}>
          {t("speaker_edit.close")}
        </button>
      </div>
    </div>
  );
}
