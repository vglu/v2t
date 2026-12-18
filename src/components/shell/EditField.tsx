/** Card 154: the field a paragraph is typed into. */
import { type ChangeEvent, type KeyboardEvent, useEffect, useLayoutEffect, useRef, useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";
import type { Editor } from "../../lib/record/edits";
import { historyKey } from "../../lib/record/historyKey";

type Props = {
  editor: Editor;
  /** The field was left by one of its own ways: the focus goes back. */
  onDone: () => void;
};

/** The line breaks of what was just put in, before the caret, become spaces;
 * those the text already has stay. `from`: where the putting in began. */
function joinPutIn(before: string, after: string, caret: number, from: number) {
  let at = 0;
  const end = Math.min(from, caret);
  while (at < end && before[at] === after[at]) at += 1;
  const put = after.slice(at, caret).replace(/\n+/g, " ");
  return { text: after.slice(0, at) + put + after.slice(caret), caret: at + put.length };
}

export function EditField({ editor, onDone }: Props) {
  const { t } = useTranslation("shell");
  const { session, failed, saved } = useSyncExternalStore(editor.subscribe, editor.snapshot);
  // "Saved" is on show: Save has nothing left to save, Cancel still puts back.
  const stored = saved !== null && saved === session?.block && !failed;
  const field = useRef<HTMLTextAreaElement>(null);
  const text = session?.text ?? "";
  /** Where the selection began when the last input was about to be made. */
  const putAt = useRef(Infinity);

  useEffect(() => {
    const own = field.current;
    // The native event: React's `onBeforeInput` is not told of a paste.
    const note = () => {
      putAt.current = own?.selectionStart ?? Infinity;
    };
    own?.addEventListener("beforeinput", note);
    own?.focus({ preventScroll: true });
    own?.setSelectionRange(own.value.length, own.value.length);
    // Once, on opening: typing does not move the view.
    own?.parentElement?.scrollIntoView?.({ block: "nearest" });
    return () => own?.removeEventListener("beforeinput", note);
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

  function onChange(event: ChangeEvent<HTMLTextAreaElement>) {
    const own = event.target;
    const from = putAt.current;
    putAt.current = Infinity;
    // What the field's own undo brings back was in the text before.
    if (!(event.nativeEvent as InputEvent).inputType?.startsWith("history")) {
      // The field knows one kind of line break.
      const before = (editor.snapshot().session?.text ?? "").replace(/\r\n?/g, "\n");
      const joined = joinPutIn(before, own.value, own.selectionEnd, from);
      if (joined.text !== own.value) {
        own.value = joined.text;
        own.setSelectionRange(joined.caret, joined.caret);
      }
    }
    editor.type(own.value);
  }

  function onKeyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    // 229: the key is the input method's, also where `isComposing` is not set.
    if (event.nativeEvent.isComposing || event.keyCode === 229) return;
    const walk = historyKey(event);
    if (event.key === "Escape") {
      // Leaves and keeps the text; only the Cancel button puts it back.
      event.preventDefault();
      event.stopPropagation();
      close();
    } else if (event.key === "Enter") {
      // No new lines are typed into a paragraph.
      event.preventDefault();
      if (event.ctrlKey || event.metaKey) close();
    } else if (walk) {
      // What is not saved yet is taken back by the field itself.
      if (editor.unsaved()) return;
      const again = walk === "redo";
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
        onChange={onChange}
        onKeyDown={onKeyDown}
      />
      {failed ? (
        <p className="record-note record-partial" role="alert">
          {t("edit.failed")}
        </p>
      ) : null}
      <div className="rt-edit-row">
        <button type="button" title={t(stored ? "edit.done_hint" : "edit.save_hint")} onClick={close}>
          {t(stored ? "edit.done" : "edit.save")}
        </button>
        <button type="button" title={t("edit.cancel_hint")} onClick={cancel}>
          {t(stored ? "edit.revert" : "edit.cancel")}
        </button>
        <span className="rt-edit-note" id="rt-edit-note">
          {t("edit.keys")} {t("edit.kept")}
        </span>
      </div>
    </div>
  );
}
