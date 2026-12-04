/** The finished text itself and what to do with it (card 98). */
import { type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  isOneOfMany,
  originOf,
  paragraphs,
  readRecordText,
  type TextProblem,
} from "../../lib/transcriptText";
import type { QueueItem } from "../../types/queue";

/** Paragraphs added to the page at a time, so a long text does not hold it up. */
const BATCH = 60;

function Sheet({ text, label }: { text: string; label: string }) {
  const all = useMemo(() => paragraphs(text), [text]);
  const [count, setCount] = useState(BATCH);
  useEffect(() => {
    if (count >= all.length) return;
    const timer = window.setTimeout(() => setCount((n) => n + BATCH), 0);
    return () => window.clearTimeout(timer);
  }, [count, all]);
  return (
    <section className="result-sheet" data-testid="result-text" aria-label={label}>
      {all.slice(0, count).map((words, i) => (
        <p key={i}>{words}</p>
      ))}
    </section>
  );
}

type Props = {
  item: QueueItem;
  path: string;
  /** Copy is the one main action of a finished record. */
  main: boolean;
  /** "Make a summary", or the way to stop it. */
  summary: ReactNode;
  redoDisabled: boolean;
  onRedo: () => void;
  onOpenFile: (path: string) => void;
  onReveal: (path: string) => void;
};

export function ResultText({
  item,
  path,
  main,
  summary,
  redoDisabled,
  onRedo,
  onOpenFile,
  onReveal,
}: Props) {
  const { t } = useTranslation("shell");
  const { t: tQueue } = useTranslation("queue");
  const [read, setRead] = useState<{ text?: string; problem?: TextProblem }>({});
  const [copied, setCopied] = useState<"copied" | "copy_failed" | null>(null);
  const asked = useRef(0);

  const load = useCallback(() => {
    const ask = ++asked.current;
    void readRecordText(item.id, path).then((answer) => {
      if (ask === asked.current) setRead(answer);
    });
  }, [item.id, path]);

  // Read again on return to the window: the file may have been edited or moved.
  useEffect(() => {
    load();
    window.addEventListener("focus", load);
    return () => {
      asked.current += 1;
      window.removeEventListener("focus", load);
    };
  }, [load]);

  const { text, problem } = read;
  const gone = problem === "missing";
  const origin = originOf(item);

  function copy(words: string) {
    setCopied(null);
    // Called at once, while the click still allows the clipboard.
    new Promise<void>((resolve) => resolve(navigator.clipboard.writeText(words))).then(
      () => setCopied("copied"),
      () => setCopied("copy_failed"),
    );
  }

  return (
    <div className="result">
      <div className="record-actions result-actions">
        {gone ? (
          <>
            <button type="button" className={main ? "primary" : undefined} onClick={load}>
              {t("result.check_again")}
            </button>
            <button type="button" disabled={redoDisabled} onClick={onRedo}>
              {t("record.redo")}
            </button>
          </>
        ) : (
          <>
            {problem ? null : (
              <button
                type="button"
                className={main ? "primary result-copy" : "result-copy"}
                disabled={text === undefined}
                onClick={() => text !== undefined && copy(text)}
              >
                {t("result.copy")}
              </button>
            )}
            <button
              type="button"
              className={main && problem ? "primary" : undefined}
              onClick={() => onOpenFile(path)}
            >
              {tQueue("actions.open_file")}
            </button>
            <button type="button" onClick={() => onReveal(path)}>
              {tQueue("actions.show_in_folder")}
            </button>
          </>
        )}
        {summary}
      </div>
      <p className="result-copied" data-testid="copy-status" role="status" aria-live="polite">
        {copied ? t(`result.${copied}`) : ""}
      </p>
      {problem ? (
        <p className="record-note record-partial" data-testid="text-problem" role="alert">
          {t(`result.problem.${problem}`)}
        </p>
      ) : null}
      {origin && !gone ? (
        <p className="record-note result-origin" data-testid="text-origin">
          {t(`result.origin.${origin}`)}
        </p>
      ) : null}
      {isOneOfMany(item) ? (
        <p className="record-note" data-testid="text-one-of-many">
          {t("result.one_of_many")}
        </p>
      ) : null}
      {text !== undefined ? (
        <Sheet key={text} text={text} label={t("result.label")} />
      ) : problem ? null : (
        <p className="record-note">{t("result.loading")}</p>
      )}
    </div>
  );
}
