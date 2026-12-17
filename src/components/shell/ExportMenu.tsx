/** "Export" beside "Copy text": the record's current text as a file (card 149). */
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { editing, type ExportFormat, exportRecord, type RecordDoc } from "../../lib/record/record";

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
  stamps: boolean;
  speakerLabel: string;
  lostLabel: string;
  /** `null`: a new export starts, or the window was closed. */
  onDone: (result: Exported | null) => void;
};

export function ExportMenu({ record, stamps, speakerLabel, lostLabel, onDone }: Props) {
  const { t } = useTranslation("shell");
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const list = useRef<HTMLDivElement>(null);
  // Which side the list lines up with when the window is too narrow for the usual one.
  const [atEnd, setAtEnd] = useState(false);

  useLayoutEffect(() => {
    // Measured from the usual place each time.
    if (!open) return setAtEnd(false);
    if (!list.current || !button.current) return;
    const own = list.current.getBoundingClientRect();
    setAtEnd(own.right > innerWidth && button.current.getBoundingClientRect().right >= own.width);
    // In a small window the page is moved, so that all of the list is seen; the
    // bar stays at the top of the view, and the list with it.
    list.current.scrollIntoView?.({ block: "nearest" });
  }, [open]);

  // A press anywhere else closes the list.
  useEffect(() => {
    if (!open) return;
    const away = (event: PointerEvent) => {
      if (!box.current?.contains(event.target as Node)) setOpen(false);
    };
    document.addEventListener("pointerdown", away);
    return () => document.removeEventListener("pointerdown", away);
  }, [open]);

  function close() {
    setOpen(false);
    button.current?.focus();
  }

  async function save(format: ExportFormat) {
    close();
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
    <div
      className="result-export"
      ref={box}
      onKeyDown={(event) => {
        if (!open || event.key !== "Escape") return;
        event.stopPropagation();
        close();
      }}
    >
      <button
        ref={button}
        type="button"
        aria-expanded={open}
        aria-controls="result-export-list"
        // `disabled` would drop the focus the list just gave back.
        aria-disabled={busy || undefined}
        onClick={() => {
          if (!busy) setOpen(!open);
        }}
      >
        {t("export.button")}
        <span aria-hidden="true"> ▾</span>
      </button>
      {open ? (
        <div
          ref={list}
          className={atEnd ? "result-export-list result-export-end" : "result-export-list"}
          id="result-export-list"
          role="group"
          aria-label={t("export.list")}
        >
          {FORMATS.map((format) => {
            const off = !record.hasTimes && TIMED.includes(format);
            return (
              <button
                key={format}
                type="button"
                disabled={off}
                aria-describedby={off ? "result-export-why" : undefined}
                onClick={() => void save(format)}
              >
                {t(`export.format.${format}`)}
              </button>
            );
          })}
          {record.hasTimes ? null : (
            <p className="record-note" id="result-export-why">
              {t("export.no_times")}
            </p>
          )}
        </div>
      ) : null}
    </div>
  );
}
