import { useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { SPEECH_LANGUAGE_OPTIONS } from "../../lib/speechLanguages";
import type { QueueItem } from "../../types/queue";

/** The language a record was transcribed in "auto" was taken for, and a way to make it
 * again in another one (card 135). */
export function DetectedLanguage({
  item,
  disabled,
  onRedoIn,
}: {
  item: QueueItem;
  /** Another run holds the program: nothing can start. */
  disabled: boolean;
  onRedoIn: (language: string) => void;
}) {
  const { t, i18n } = useTranslation("shell");
  const { t: tQueue } = useTranslation("queue");
  const [open, setOpen] = useState(false);
  const id = useId();
  const heard = item.detectedLanguage;
  // Both "auto" and the language heard gave this text: neither is offered.
  const choices = SPEECH_LANGUAGE_OPTIONS.filter(({ value }) => value && value !== heard);
  const ui = i18n.language.split("-")[0];
  const [chosen, setChosen] = useState<string>(
    () => (choices.find(({ value }) => value === ui) ?? choices[0]).value,
  );
  if (
    !heard ||
    item.language !== null ||
    item.noSpeech ||
    item.transcribe.status !== "done"
  ) {
    return null;
  }
  const known = SPEECH_LANGUAGE_OPTIONS.find(({ value }) => value === heard);
  const name = known
    ? tQueue(`language.options.${known.key}`, { defaultValue: known.defaultLabel })
    : nameOf(heard, i18n.language);

  return (
    <div className="record-detected" data-testid="record-detected-language">
      <p>
        {t("record.detected.line", { language: name })}{" "}
        <button
          type="button"
          aria-expanded={open}
          aria-controls={id}
          onClick={() => setOpen((v) => !v)}
        >
          {t("record.detected.choose")}
        </button>
      </p>
      {open ? (
        <div id={id} className="record-detected-choice">
          <label className="record-language">
            <span>{t("record.language")}</span>
            <select
              className="queue-language-select"
              value={chosen}
              onChange={(event) => setChosen(event.target.value)}
            >
              {choices.map(({ value, key, defaultLabel }) => (
                <option key={value} value={value}>
                  {tQueue(`language.options.${key}`, { defaultValue: defaultLabel })}
                </option>
              ))}
            </select>
          </label>
          <button type="button" disabled={disabled} onClick={() => onRedoIn(chosen)}>
            {t("record.detected.run")}
          </button>
        </div>
      ) : null}
    </div>
  );
}

/** The usual name of a language code in the language of the interface. */
function nameOf(code: string, locale: string): string {
  try {
    return new Intl.DisplayNames([locale], { type: "language" }).of(code) ?? code;
  } catch {
    return code;
  }
}
