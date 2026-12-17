/**
 * Card 155: "Find and replace" over the data of a record. The list shows what
 * would be replaced, with the time of each phrase, before anything is changed.
 * "Replace" changes the chosen match (a normal edit of one phrase); "Replace
 * all" is one operation of the record, taken back by one undo.
 */
import { useId, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import type { Editor } from "../../lib/record/edits";
import { type FindSpec, previewOf, replaceMatch } from "../../lib/record/findReplace";
import { clock } from "../../lib/record/layout";
import type { RecordDoc } from "../../lib/record/record";

/** Rows drawn; the number in the buttons and the status counts all of them. */
export const ROWS = 200;
/** Characters of the phrase shown on each side of a match. */
const AROUND = 40;

type Props = {
  doc: RecordDoc;
  editor: Editor;
  /** Brings the phrase into view in the text. */
  onShow: (phraseId: number) => void;
  onClose: () => void;
};

export function FindReplacePanel({ doc, editor, onShow, onClose }: Props) {
  const { t } = useTranslation("shell");
  const ids = { find: useId(), replace: useId(), list: useId() };
  const [find, setFind] = useState("");
  const [replace, setReplace] = useState("");
  const [caseSensitive, setCaseSensitive] = useState(false);
  const [wholeWord, setWholeWord] = useState(false);
  const [at, setAt] = useState(0);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);

  const spec: FindSpec = { find, caseSensitive, wholeWord };
  const preview = useMemo(
    () => previewOf(doc.phrases, { find, caseSensitive, wholeWord }),
    [doc.phrases, find, caseSensitive, wholeWord],
  );
  const flat = useMemo(
    () => preview.hits.flatMap((hit) => hit.matches.map((match) => ({ hit, match }))),
    [preview],
  );
  const current = Math.min(at, Math.max(flat.length - 1, 0));
  const chosen = flat[current];

  async function run(work: () => Promise<boolean>) {
    setBusy(true);
    setFailed(false);
    try {
      setFailed(!(await work()));
    } finally {
      setBusy(false);
    }
  }

  const replaceOne = () =>
    chosen &&
    run(() =>
      editor.replaceTexts([
        { phraseId: chosen.hit.phraseId, text: replaceMatch(chosen.hit.text, chosen.match, replace) },
      ]),
    );
  const replaceAll = () => run(() => editor.replaceAll({ ...spec, replace }));

  const rows = flat.slice(0, ROWS);
  return (
    <section className="rt-replace" aria-label={t("replace.title")}>
      <div className="rt-replace-head">
        <h3>{t("replace.title")}</h3>
        <button type="button" onClick={onClose}>
          {t("replace.close")}
        </button>
      </div>
      <div className="rt-replace-fields">
        <label htmlFor={ids.find}>{t("replace.find")}</label>
        <input
          id={ids.find}
          type="text"
          value={find}
          autoFocus
          autoComplete="off"
          onChange={(event) => {
            setFind(event.target.value);
            setAt(0);
          }}
        />
        <label htmlFor={ids.replace}>{t("replace.with")}</label>
        <input
          id={ids.replace}
          type="text"
          value={replace}
          autoComplete="off"
          onChange={(event) => setReplace(event.target.value)}
        />
      </div>
      <div className="rt-replace-options">
        <label>
          <input
            type="checkbox"
            checked={caseSensitive}
            onChange={(event) => setCaseSensitive(event.target.checked)}
          />{" "}
          {t("replace.case")}
        </label>
        <label>
          <input
            type="checkbox"
            checked={wholeWord}
            onChange={(event) => setWholeWord(event.target.checked)}
          />{" "}
          {t("replace.word")}
        </label>
      </div>
      <p className="rt-count" role="status" data-testid="replace-count">
        {find
          ? preview.total
            ? t("replace.found", { n: preview.total, phrases: preview.hits.length })
            : t("replace.none")
          : t("replace.hint")}
      </p>
      <div className="rt-replace-buttons">
        <button type="button" disabled={busy || !chosen} onClick={() => void replaceOne()}>
          {t("replace.one")}
        </button>
        <button
          type="button"
          disabled={busy || preview.total === 0}
          onClick={() => void replaceAll()}
        >
          {t("replace.all", { n: preview.total })}
        </button>
      </div>
      {failed ? (
        <p className="record-note record-partial" role="alert">
          {t("replace.failed")}
        </p>
      ) : null}
      {rows.length ? (
        <ul id={ids.list} className="rt-replace-list" aria-label={t("replace.list")}>
          {rows.map(({ hit, match }, i) => {
            const from = Math.max(0, match.from - AROUND);
            const to = Math.min(hit.text.length, match.to + AROUND);
            return (
              <li key={`${hit.phraseId}:${match.from}`}>
                <button
                  type="button"
                  className="rt-replace-row"
                  aria-current={i === current ? "true" : undefined}
                  onClick={() => {
                    setAt(i);
                    onShow(hit.phraseId);
                  }}
                >
                  <span className="rt-replace-time">
                    {hit.startMs === null ? "—" : clock(hit.startMs)}
                  </span>
                  <span className="rt-replace-text">
                    {from > 0 ? "…" : ""}
                    {hit.text.slice(from, match.from)}
                    <mark>{hit.text.slice(match.from, match.to)}</mark>
                    {hit.text.slice(match.to, to)}
                    {to < hit.text.length ? "…" : ""}
                  </span>
                </button>
              </li>
            );
          })}
        </ul>
      ) : null}
      {flat.length > ROWS ? (
        <p className="rt-count">{t("replace.more", { n: flat.length - ROWS })}</p>
      ) : null}
    </section>
  );
}
