/**
 * The one "Delete record…" of the record's screen (cards 165, 211): the record leaves the
 * list; with the box ticked its edits, saved audio and folder go as well. The files of the
 * result folder stay. A record that has no stored record has no box.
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
  /** `undefined`: nothing is stored besides the row. */
  record?: RecordDoc;
  stamps: boolean;
  speakerLabel: string;
  lostLabel: string;
  /** Takes the record out of the list; it is told after the stored record went, if asked. */
  onRemove: () => void;
  /** Card 220: work goes on for this record, and deleting it stops the work. */
  stops?: boolean;
  /** Card 208: the feed's "⋯" menu asks the same dialog; then there is no button of its own. */
  asked?: { dismiss: () => void };
};

type Said =
  | { kind: "exporting" }
  | { kind: "exported"; name: string }
  | { kind: "not_exported" }
  | { kind: "export_failed" };

export function DeleteRecord({ record, stamps, speakerLabel, lostLabel, onRemove, stops, asked }: Props) {
  const { t } = useTranslation("shell");
  const [asking, setAsking] = useState(Boolean(asked));
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  const [said, setSaid] = useState<Said>();
  const [alsoStored, setAlsoStored] = useState(false);
  const bodyId = useId();

  function close() {
    if (busy) return;
    setAsking(false);
    setFailed(false);
    setSaid(undefined);
    setAlsoStored(false);
    asked?.dismiss();
  }

  async function exportFirst() {
    // Hold the other buttons while the save dialog is open: a second click
    // must not open two dialogs, and Delete must not run while the export is
    // still reading the record.
    if (!record) return;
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
      if (record && alsoStored) {
        await editing.settle();
        await deleteRecord(record.id);
      }
      setAsking(false);
      onRemove();
      asked?.dismiss();
    } catch {
      setFailed(true);
    } finally {
      setBusy(false);
    }
  }

  return (
    <>
      {asked ? null : (
        <button type="button" onClick={() => setAsking(true)}>
          {t("result.delete.button")}
        </button>
      )}
      {asking ? (
        <Dialog title={t("result.delete.title")} onClose={close} describedBy={bodyId}>
          <p id={bodyId}>{t("result.delete.body")}</p>
          {stops ? <p>{t("result.delete.stops")}</p> : null}
          {record ? (
            <label className="delete-also">
              <input
                type="checkbox"
                checked={alsoStored}
                disabled={busy}
                onChange={(e) => setAlsoStored(e.target.checked)}
              />{" "}
              {t("result.delete.with_audio")}
            </label>
          ) : null}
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
            {record ? (
              <button type="button" onClick={() => void exportFirst()} disabled={busy}>
                {t("result.delete.export_first")}
              </button>
            ) : null}
            <button type="button" className="primary" onClick={() => void remove()} disabled={busy}>
              {t("result.delete.confirm")}
            </button>
          </div>
        </Dialog>
      ) : null}
    </>
  );
}
