/**
 * "Delete record" on the record's screen (card 165, design §5): the edits, the saved
 * audio and the folder of the record go. The files of the result folder and the row of
 * the queue stay. The question has the words of the design and offers "Export text first".
 */
import { useId, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  deleteRecord,
  editing,
  exportRecord,
  type RecordDoc,
} from "../../lib/record/record";
import { nameAndFolder } from "../../lib/transcriptText";
import { plainPath } from "../../lib/plainPath";
import { Dialog } from "../Modal";

type Props = {
  record: RecordDoc;
  stamps: boolean;
  speakerLabel: string;
  lostLabel: string;
  /** The record is gone: the screen shows the file again. */
  onDeleted: () => void;
};

type Said =
  | { kind: "exporting" }
  | { kind: "exported"; name: string }
  | { kind: "not_exported" }
  | { kind: "export_failed" };

export function DeleteRecord({ record, stamps, speakerLabel, lostLabel, onDeleted }: Props) {
  const { t } = useTranslation("shell");
  const [asking, setAsking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  const [said, setSaid] = useState<Said>();
  const bodyId = useId();

  function close() {
    if (busy) return;
    setAsking(false);
    setFailed(false);
    setSaid(undefined);
  }

  async function exportFirst() {
    // Hold the other buttons while the save dialog is open: a second click
    // must not open two dialogs, and Delete must not run while the export is
    // still reading the record.
    setBusy(true);
    setSaid({ kind: "exporting" });
    try {
      // A change typed a moment ago goes into the file.
      const stored = editing.store(record.id);
      if (stored && !(await stored)) return setSaid({ kind: "export_failed" });
      const path = await exportRecord(record.id, "txt", stamps, speakerLabel, lostLabel);
      setSaid(
        path
          ? { kind: "exported", name: nameAndFolder(plainPath(path)).name }
          : { kind: "not_exported" },
      );
    } catch {
      setSaid({ kind: "export_failed" });
    } finally {
      setBusy(false);
    }
  }

  async function remove() {
    setBusy(true);
    setFailed(false);
    try {
      await editing.settle();
      await deleteRecord(record.id);
      setAsking(false);
      onDeleted();
    } catch {
      setFailed(true);
    } finally {
      setBusy(false);
    }
  }

  return (
    <>
      <button type="button" className="text-link" onClick={() => setAsking(true)}>
        {t("result.delete.button")}
      </button>
      {asking ? (
        <Dialog title={t("result.delete.title")} onClose={close} describedBy={bodyId}>
          <p id={bodyId}>{t("result.delete.body")}</p>
          {said ? (
            <p className="record-note" role="status">
              {said.kind === "exported"
                ? t("result.delete.exported", { name: said.name })
                : t(`result.delete.${said.kind}`)}
            </p>
          ) : null}
          {failed ? (
            <p className="record-note record-partial" role="alert">
              {t("result.delete.failed")}
            </p>
          ) : null}
          <div className="modal-actions">
            <button type="button" onClick={close} disabled={busy}>
              {t("result.delete.cancel")}
            </button>
            <button type="button" onClick={() => void exportFirst()} disabled={busy}>
              {t("result.delete.export_first")}
            </button>
            <button type="button" className="primary" onClick={() => void remove()} disabled={busy}>
              {t("result.delete.confirm")}
            </button>
          </div>
        </Dialog>
      ) : null}
    </>
  );
}
