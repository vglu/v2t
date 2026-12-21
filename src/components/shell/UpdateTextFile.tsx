/** "Update the text file in the folder" beside "Export" (card 160): the record's current text goes
 * into the file of the result, unless that file was changed outside the program. */
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { editing, type RecordDoc, updateRecordTextFile } from "../../lib/record/record";
import { type Exported, refusal } from "./ExportMenu";

/** Runs the update; `saveAsNew` saves under the name that was offered after a refusal. */
export async function updateTextFile(
  record: RecordDoc,
  stamps: boolean,
  speakerLabel: string,
  lostLabel: string,
  saveAsNew: boolean,
  onDone: (result: Exported | null) => void,
) {
  onDone(null);
  try {
    // A change typed a moment ago goes into the file.
    const stored = editing.store(record.id);
    if (stored && !(await stored)) return onDone({ kind: "not_saved" });
    const done = await updateRecordTextFile(record.id, stamps, speakerLabel, lostLabel, saveAsNew);
    onDone({ kind: done.status === "written" ? "updated" : "changed", path: done.path });
  } catch (error) {
    onDone(refusal(error));
  }
}

type Props = {
  record: RecordDoc;
  stamps: boolean;
  speakerLabel: string;
  lostLabel: string;
  onDone: (result: Exported | null) => void;
  /** Told when the press is taken: the menu it stands in closes. */
  onStart?: () => void;
};

export function UpdateTextFile({ record, stamps, speakerLabel, lostLabel, onDone, onStart }: Props) {
  const { t } = useTranslation("shell");
  const [busy, setBusy] = useState(false);
  return (
    <button
      type="button"
      aria-disabled={busy || undefined}
      onClick={async () => {
        if (busy) return;
        onStart?.();
        setBusy(true);
        try {
          await updateTextFile(record, stamps, speakerLabel, lostLabel, false, onDone);
        } finally {
          setBusy(false);
        }
      }}
    >
      {t("export.update")}
    </button>
  );
}
