/** Card 154: the field a paragraph is typed into. */
import { type KeyboardEvent, useEffect, useLayoutEffect, useRef, useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";
import type { Editor } from "../../lib/record/edits";

type Props = {
  editor: Editor;
  /** The field was left by one of its own ways: the focus goes back. */
  onDone: () => void;
};

export function EditField({ editor, onDone }: Props) {
  const { t } = useTranslation("shell");
  const { session, failed } = useSyncExternalStore(editor.subscribe, editor.snapshot);
  const field = useRef<HTMLTextAreaElement>(null);
  const text = session?.text ?? "";

  useEffect(() => {
    const own = field.current;
    own?.focus({ preventScroll: true });
    own?.setSelectionRange(own.value.length, own.value.length);
    // Once, on opening: typing does not move the view.
    own?.parentElement?.scrollIntoView?.({ block: "nearest" });
  }, []);
  // As tall as its text, also where `field-sizing` is not known.
  useLayoutEffect(() => {
    const own = field.current;
    if (!own || !own.scrollHeight) return;
    own.style.height = "auto";
    own.style.height = `${own.scrollHeight + own.offsetHeight - own.clientHeight}px`;
  }, [text]);

  function close() {
    void editor.close().then((closed) => {
      if (closed) onDone();
    });
  }

  function cancel() {
    void editor.cancel();
    onDone();
  }

  function onKeyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (event.nativeEvent.isComposing) return;
    const command = event.ctrlKey || event.metaKey;
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      cancel();
    } else if (command && event.key === "Enter") {
      event.preventDefault();
      close();
    } else if (command && !event.altKey && (event.code === "KeyZ" || event.code === "KeyY")) {
      // What is not saved yet is taken back by the field itself.
      if (editor.unsaved()) return;
      const again = event.code === "KeyY" || event.shiftKey;
      const { doc } = editor.snapshot();
      if (!(again ? doc.canRedo : doc.canUndo)) return;
      event.preventDefault();
      void (again ? editor.redo() : editor.undo());
    }
  }

  return (
    <div
      className="rt-editor"
      onBlur={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget)) void editor.flush();
      }}
    >
      <textarea
        ref={field}
        aria-label={t("edit.field")}
        aria-describedby="rt-edit-note"
        rows={2}
        value={text}
        onChange={(event) => editor.type(event.target.value)}
        onKeyDown={onKeyDown}
      />
      {failed ? (
        <p className="record-note record-partial" role="alert">
          {t("edit.failed")}
        </p>
      ) : null}
      <div className="rt-edit-row">
        <button type="button" onClick={close}>
          {t("edit.save")}
        </button>
        <button type="button" onClick={cancel}>
          {t("edit.cancel")}
        </button>
        <span className="rt-edit-note" id="rt-edit-note">
          {t("edit.keys")} {t("edit.kept")}
        </span>
      </div>
    </div>
  );
}
