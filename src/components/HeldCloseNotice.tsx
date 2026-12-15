/** Card 154: the window stayed open because typed text could not be saved. */
import { useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";
import { heldClose, type HeldClose } from "../lib/record/record";
import { Dialog } from "./Modal";

export function HeldCloseNotice() {
  const held = useSyncExternalStore(heldClose.subscribe, heldClose.get);
  return held ? <Notice held={held} /> : null;
}

function Notice({ held }: { held: HeldClose }) {
  const { t } = useTranslation("shell");
  return (
    <Dialog title={t("edit.held_title")} onClose={held.keep}>
      <p>{t("edit.held_text")}</p>
      {held.edits.map((edit, at) => (
        <label key={at} className="held-edit">
          <span>{edit.title}</span>
          <textarea readOnly rows={5} value={edit.text} />
        </label>
      ))}
      <div className="modal-actions">
        <button type="button" onClick={held.keep}>
          {t("edit.held_keep")}
        </button>
        <button type="button" className="primary" onClick={held.retry}>
          {t("edit.held_retry")}
        </button>
      </div>
    </Dialog>
  );
}
