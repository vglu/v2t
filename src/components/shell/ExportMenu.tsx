/** "Save as ▾" (cards 149, 210): the record's current text as a file, and the other ways
 * to put it into the result folder: update the file there, show it. */
import { type ReactNode, useState } from "react";
import { useTranslation } from "react-i18next";
import { editing, type ExportFormat, exportRecord, type RecordDoc } from "../../lib/record/record";
import { ActionMenu } from "./ActionMenu";

const FORMATS: ExportFormat[] = ["txt", "srt", "vtt", "json"];
/** These are made of phrase times. */
const TIMED: ExportFormat[] = ["srt", "vtt"];

/** What the last export came to; `saved` names the file. */
export type Exported =
  | { kind: "saved" | "updated" | "changed"; path: string }
  | { kind: "replace" | "no_times" | "empty" | "not_saved" | "failed" | "no_file" };

export const refusal = (error: unknown): Exported => {
  const message = error instanceof Error ? error.message : String(error);
  if (message.startsWith("export-would-replace-result")) return { kind: "replace" };
  if (message.startsWith("record-no-timings")) return { kind: "no_times" };
  if (message.startsWith("record-empty-text")) return { kind: "empty" };
  if (message.startsWith("update-no-file")) return { kind: "no_file" };
  return { kind: "failed" };
};

type Props = {
  record: RecordDoc;
  /** A job of the API cannot be made again (card 221). */
  api?: boolean;
  stamps: boolean;
  speakerLabel: string;
  lostLabel: string;
  /** `null`: a new export starts, or the window was closed. */
  onDone: (result: Exported | null) => void;
  /** More items under the formats, after a line; `close` shuts the list. */
  more?: (close: () => void) => ReactNode;
};

export function ExportMenu({ record, api, stamps, speakerLabel, lostLabel, onDone, more }: Props) {
  const { t } = useTranslation("shell");
  const [busy, setBusy] = useState(false);

  async function save(format: ExportFormat) {
    setBusy(true);
    onDone(null);
    try {
      // A change typed a moment ago goes into the file.
      const stored = editing.store(record.id);
      if (stored && !(await stored)) return onDone({ kind: "not_saved" });
      const path = await exportRecord(record.id, format, stamps, speakerLabel, lostLabel);
      onDone(path ? { kind: "saved", path } : null);
    } catch (error) {
      onDone(refusal(error));
    } finally {
      setBusy(false);
    }
  }

  return (
    <ActionMenu
      id="result-export-list"
      className="result-export"
      busy={busy}
      listLabel={t("export.list")}
      label={
        <>
          {t("export.button")}
          <span aria-hidden="true"> ▾</span>
        </>
      }
    >
      {(close) => (
        <>
          {FORMATS.map((format) => {
            const off = !record.hasTimes && TIMED.includes(format);
            return (
              <button
                key={format}
                type="button"
                disabled={off}
                aria-describedby={off ? "result-export-why" : undefined}
                onClick={() => {
                  close();
                  void save(format);
                }}
              >
                {t(`export.format.${format}`)}
              </button>
            );
          })}
          {record.hasTimes ? null : (
            <p className="record-note" id="result-export-why">
              {t(api ? "export.no_times_api" : "export.no_times")}
            </p>
          )}
          {more ? (
            <>
              <hr className="result-menu-line" />
              {more(close)}
            </>
          ) : null}
        </>
      )}
    </ActionMenu>
  );
}
