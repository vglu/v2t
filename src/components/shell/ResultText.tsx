/** The finished text itself and what to do with it (card 98). */
import { type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { sendLines, serviceLabel, type ServiceLabel } from "../../lib/addInput";
import { paragraphAt } from "../../lib/briefResult";
import { briefServiceReady } from "../../lib/briefService";
import { isNoSpeech } from "../../lib/errorCatalog";
import {
  isOneOfMany,
  languageMismatch,
  nameAndFolder,
  originOf,
  paragraphs,
  readRecordText,
  type TextProblem,
} from "../../lib/transcriptText";
import type { QueueItem } from "../../types/queue";
import type { AppSettings } from "../../types/settings";
import { plainPath } from "../../lib/plainPath";

/** Paragraphs added to the page at a time, so a long text does not hold it up. */
const BATCH = 60;
/** From about this length the end is out of sight, so it is named. */
const LONG = 2000;
/** How long the copy button says it has copied. */
const TICK_MS = 2000;

/** A time mark of the summary that was pressed; `seq` tells two presses apart. */
export type Jump = { time: string; timed: string; seq: number };

function Sheet({ text, jump }: { text: string; jump?: Jump }) {
  const { t } = useTranslation("shell");
  const all = useMemo(() => paragraphs(text), [text]);
  const at = useMemo(
    () => (jump ? paragraphAt(text, jump.timed, jump.time) : -1),
    [text, jump],
  );
  const [more, setCount] = useState(BATCH);
  // The paragraph asked for is on the page, however far down it is.
  const count = Math.max(more, at + 1);
  const marked = useRef<HTMLParagraphElement>(null);
  useEffect(() => {
    marked.current?.focus({ preventScroll: true });
    marked.current?.scrollIntoView?.({ block: "center" });
  }, [at, jump]);
  return (
    <>
      {jump && at < 0 ? (
        <p className="record-note record-partial" role="status">
          {t("result.place_not_found")}
        </p>
      ) : null}
      <section className="result-sheet" data-testid="result-text" aria-label={t("result.label")}>
        {all.slice(0, count).map((words, i) =>
          i === at ? (
            <p key={i} ref={marked} className="result-at" tabIndex={-1}>
              <span className="result-at-time">{jump!.time}</span>
              {words}
            </p>
          ) : (
            <p key={i}>{words}</p>
          ),
        )}
      </section>
      {count < all.length ? (
        <button type="button" className="result-more" onClick={() => setCount(count + BATCH)}>
          {t("result.more")}
        </button>
      ) : text.length > LONG ? (
        <p className="record-note result-end">{t("result.whole")}</p>
      ) : null}
    </>
  );
}

const written = ({ name, host }: ServiceLabel) => (host ? `${name} (${host})` : name);

type Props = {
  item: QueueItem;
  path: string;
  settings: AppSettings;
  /** Copy is the one main action of a finished record. */
  main: boolean;
  /** "Make a summary", or the way to stop it. */
  summary: ReactNode;
  summaryRunning: boolean;
  redoDisabled: boolean;
  onRedo: () => void;
  onOpenFile: (path: string) => void;
  onReveal: (path: string) => void;
  /** Opens the choice of who recognises the speech. */
  onSwitchLocal?: () => void;
  /** Shows and marks the paragraph said at a time. */
  jump?: Jump;
  /** Told when the file read has no words in it. */
  onNoSpeech?: () => void;
};

export function ResultText({
  item,
  path,
  settings,
  main,
  summary,
  summaryRunning,
  redoDisabled,
  onRedo,
  onOpenFile,
  onReveal,
  onSwitchLocal,
  jump,
  onNoSpeech,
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

  useEffect(() => {
    if (copied !== "copied") return;
    const timer = window.setTimeout(() => setCopied(null), TICK_MS);
    return () => window.clearTimeout(timer);
  }, [copied]);

  const { text, problem } = read;
  // The file of a playlist is one video of it: its silence says nothing of the rest.
  const silent = text !== undefined && isNoSpeech(text) && !isOneOfMany(item);
  useEffect(() => {
    if (silent) onNoSpeech?.();
  }, [silent, onNoSpeech]);
  const gone = problem === "missing";
  const origin = originOf(item);
  const ticked = copied === "copied";
  const mismatch = useMemo(
    () => text !== undefined && languageMismatch(text, item.language),
    [text, item.language],
  );
  // What a redo would do with the settings as they are now.
  const cloudNow = sendLines(settings, [], false).some((line) => line.key === "audioGoes");
  const summaryTo = briefServiceReady(settings)
    ? sendLines(settings, [], true).find((line) => line.key === "summaryGoes")
    : undefined;

  function copy(words: string) {
    setCopied(null);
    // Called at once, while the click still allows the clipboard.
    new Promise<void>((resolve) => resolve(navigator.clipboard.writeText(words))).then(
      () => setCopied("copied"),
      () => setCopied("copy_failed"),
    );
  }

  const problemNote = problem ? (
    <p className="record-note record-partial" data-testid="text-problem" role="alert">
      {t(`result.problem.${problem}`)}
    </p>
  ) : null;

  if (gone) {
    const { name, folder } = nameAndFolder(plainPath(path));
    return (
      <div className="result">
        {problemNote}
        <p className="record-note">{t("result.file", { name })}</p>
        <div className="record-actions result-actions">
          <button
            type="button"
            className={main ? "primary" : undefined}
            aria-describedby="result-redo-note"
            disabled={redoDisabled}
            onClick={onRedo}
          >
            {t("record.redo")}
          </button>
          <button type="button" onClick={() => onReveal(folder)}>
            {tQueue("actions.show_in_folder")}
          </button>
          <button type="button" className="text-link" onClick={load}>
            {t("result.check_again")}
          </button>
          {summaryRunning ? summary : null}
        </div>
        <p className="record-note" id="result-redo-note">
          {t(cloudNow ? "result.redo_note_cloud" : "result.redo_note")}
        </p>
      </div>
    );
  }

  return (
    <div className="result">
      <div className="record-actions result-actions">
        {problem ? null : (
          <button
            type="button"
            className={main ? "primary result-copy" : "result-copy"}
            disabled={text === undefined}
            onClick={() => text !== undefined && copy(text)}
          >
            {ticked ? (
              <>
                <span aria-hidden="true">✓ </span>
                {t("result.copied")}
              </>
            ) : (
              t("result.copy")
            )}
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
      </div>
      {/* A success is seen on the button; this line only says it aloud. */}
      <p
        className={ticked || !copied ? "sr-only" : "result-copied"}
        data-testid="copy-status"
        role="status"
        aria-live="polite"
      >
        {copied ? t(`result.${copied}`) : ""}
      </p>
      {summary ? (
        <div className="result-summary">
          {summary}
          {summaryRunning ? null : (
            <p className="record-note" id="result-summary-note">
              {t("result.summary_note")}
              {summaryTo && "to" in summaryTo
                ? ` ${t(item.briefVideo ? "result.summary_sends_frames" : "result.summary_sends", {
                    to: written(summaryTo.to),
                  })}`
                : ""}
            </p>
          )}
        </div>
      ) : null}
      {problemNote}
      {origin ? (
        <p className="record-note result-origin" data-testid="text-origin">
          {origin === "cloud" && item.madeByHost
            ? t("result.origin.cloud_named", {
                service: written(serviceLabel(item.madeByHost)),
              })
            : t(`result.origin.${origin}`)}
          {origin === "cloud" && cloudNow && onSwitchLocal ? (
            <>
              {" "}
              <button type="button" className="text-link" onClick={onSwitchLocal}>
                {t("result.switch_local")}
              </button>
            </>
          ) : null}
        </p>
      ) : null}
      {mismatch ? (
        <p className="record-note record-partial" data-testid="text-language">
          {t("result.language_hint", {
            language: tQueue(`language.options.${item.language}`, {
              defaultValue: item.language ?? "",
            }),
          })}
        </p>
      ) : null}
      {isOneOfMany(item) ? (
        <p className="record-note" data-testid="text-one-of-many">
          {t("result.one_of_many")}
        </p>
      ) : null}
      {text !== undefined ? (
        <Sheet key={text} text={text} jump={jump} />
      ) : problem ? null : (
        <p className="record-note">{t("result.loading")}</p>
      )}
      <p className="record-note">
        {t("record.saved_as")} <span className="record-path">{plainPath(path)}</span>
      </p>
    </div>
  );
}
