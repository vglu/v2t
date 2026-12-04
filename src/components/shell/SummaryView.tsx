/** The summary of a finished record, with its transcript under it (card 99). */
import { type ReactNode, useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { sendLines, serviceLabel } from "../../lib/addInput";
import { loadSummary, type SavedSummary } from "../../lib/briefResult";
import { briefServiceReady } from "../../lib/briefService";
import { nameAndFolder } from "../../lib/transcriptText";
import type { QueueItem } from "../../types/queue";
import type { AppSettings } from "../../types/settings";
import type { Jump } from "./ResultText";

const TICK_MS = 2000;

/** What the transcript under the summary is given. */
export type TranscriptSlot = { main: boolean; jump?: Jump };

type Props = {
  item: QueueItem;
  /** The transcript the summary was made from. */
  path: string;
  settings: AppSettings;
  /** This screen holds the one main action. */
  main: boolean;
  running: boolean;
  /** Stops the summary being written. */
  onStop: () => void;
  onRepeat: () => void;
  onSetUp?: () => void;
  onOpenFile: (path: string) => void;
  onReveal: (path: string) => void;
  transcript: (slot: TranscriptSlot) => ReactNode;
};

export function SummaryView({
  item,
  path,
  settings,
  main,
  running,
  onStop,
  onRepeat,
  onSetUp,
  onOpenFile,
  onReveal,
  transcript,
}: Props) {
  const { t } = useTranslation("shell");
  const { t: tQueue } = useTranslation("queue");
  // Undefined: not asked yet. Null: there is none.
  const [saved, setSaved] = useState<SavedSummary | null>();
  const [copied, setCopied] = useState<"copied" | "copy_failed" | null>(null);
  // Null: the user has not chosen; without a summary the text is shown.
  const [chosen, setChosen] = useState<boolean | null>(null);
  const [jump, setJump] = useState<Jump>();
  const asked = useRef(0);

  const load = useCallback(() => {
    const ask = ++asked.current;
    void loadSummary(path).then((answer) => {
      if (ask === asked.current) setSaved(answer);
    });
  }, [path]);

  // Read again when a repeat ends, and on return to the window.
  useEffect(() => {
    load();
    window.addEventListener("focus", load);
    return () => {
      asked.current += 1;
      window.removeEventListener("focus", load);
    };
  }, [load, running]);

  useEffect(() => {
    if (copied !== "copied") return;
    const timer = window.setTimeout(() => setCopied(null), TICK_MS);
    return () => window.clearTimeout(timer);
  }, [copied]);

  const issue = running ? undefined : item.summaryIssue;
  const shown = chosen ?? saved === null;
  const ready = briefServiceReady(settings);
  const to = ready
    ? sendLines(settings, [], true).find((line) => line.key === "summaryGoes")
    : undefined;
  const service = to && "to" in to ? to.to.name : undefined;

  function copy(words: string) {
    setCopied(null);
    new Promise<void>((resolve) => resolve(navigator.clipboard.writeText(words))).then(
      () => setCopied("copied"),
      () => setCopied("copy_failed"),
    );
  }

  const repeat = (primary: boolean) => (
    <div className="summary-repeat">
      <button
        type="button"
        className={primary ? "primary" : undefined}
        aria-describedby="summary-repeat-note"
        onClick={onRepeat}
      >
        {t("summary.again")}
      </button>
      <p className="record-note" id="summary-repeat-note">
        {t("summary.again_note")}
        {service
          ? ` ${t(item.briefVideo ? "summary.again_sends_frames" : "summary.again_sends", {
              to: service,
            })}`
          : ""}
      </p>
    </div>
  );

  /** The one way to ask for the summary, in the words that fit the state. */
  function again() {
    if (running || issue === "summaryNotConfigured") return null;
    // A failure is known from the record itself, before the disk is asked.
    if (issue === "summaryFailed") return repeat(main);
    if (saved === undefined) return null;
    if (saved) return repeat(false);
    return (
      <div className="summary-repeat">
        <button type="button" aria-describedby="summary-repeat-note" onClick={onRepeat}>
          {t("result.summary")}
        </button>
        <p className="record-note" id="summary-repeat-note">
          {t("result.summary_note")}
          {service ? ` ${t("result.summary_sends", { to: service })}` : ""}
        </p>
      </div>
    );
  }

  const time = (value: string | null) => {
    if (!value) return null;
    const timed = saved?.files.timed;
    return timed ? (
      <button
        type="button"
        className="summary-time"
        aria-label={t("summary.show_at", { time: value })}
        onClick={() => {
          setChosen(true);
          setJump((last) => ({ time: value, timed, seq: (last?.seq ?? 0) + 1 }));
        }}
      >
        {value}
      </button>
    ) : (
      <span className="summary-time-plain">{value}</span>
    );
  };

  const items = (title: string, list: Array<{ text: string; time: string | null }>) => (
    <section>
      <h3>{title}</h3>
      {list.length > 0 ? (
        <ul>
          {list.map((entry, i) => (
            <li key={i}>
              {entry.text} {time(entry.time)}
            </li>
          ))}
        </ul>
      ) : (
        <p className="record-note">{t("summary.none")}</p>
      )}
    </section>
  );

  function summaryOf({ files, result, clipboard }: SavedSummary) {
    const lacks = [
      result.incomplete.withoutFrames ? t("summary.lacks.frames") : null,
      result.incomplete.transcriptGaps ? t("summary.lacks.gaps") : null,
      result.incomplete.missingParts.includes("markdown") ? t("summary.lacks.markdown") : null,
    ].filter(Boolean);
    const { folder } = nameAndFolder(files.data);
    const names = [files.pdf, files.markdown]
      .filter((file): file is string => Boolean(file))
      .map((file) => nameAndFolder(file).name);
    const { model, host } = result.madeBy;
    const author = [host ? serviceLabel(host).name : "", model].filter(Boolean).join(", ");
    const ticked = copied === "copied";
    return (
      <div className="summary-result" data-testid="summary-result">
        <div className="record-actions result-actions">
          <button
            type="button"
            className={main && !issue ? "primary result-copy" : "result-copy"}
            onClick={() => copy(clipboard)}
          >
            {ticked ? (
              <>
                <span aria-hidden="true">✓ </span>
                {t("result.copied")}
              </>
            ) : (
              t("summary.copy")
            )}
          </button>
          {files.pdf ? (
            <button type="button" onClick={() => onOpenFile(files.pdf!)}>
              {t("summary.open_pdf")}
            </button>
          ) : null}
          {files.markdown ? (
            <button type="button" onClick={() => onOpenFile(files.markdown!)}>
              {t("summary.open_markdown")}
            </button>
          ) : null}
          <button type="button" onClick={() => onReveal(files.pdf ?? files.data)}>
            {tQueue("actions.show_in_folder")}
          </button>
        </div>
        <p
          className={ticked || !copied ? "sr-only" : "result-copied"}
          role="status"
          aria-live="polite"
        >
          {copied ? t(`result.${copied}`) : ""}
        </p>
        {lacks.length > 0 ? (
          <p className="record-note record-partial" data-testid="summary-incomplete">
            {t("summary.incomplete", { what: lacks.join("; ") })}
          </p>
        ) : null}

        <section>
          <h3>{t("summary.short")}</h3>
          <p>{result.summary || result.purpose || t("summary.none")}</p>
        </section>
        {items(t("summary.decisions"), result.decisions)}
        <section>
          <h3>{t("summary.tasks")}</h3>
          {result.tasks.length > 0 ? (
            <ul>
              {result.tasks.map((task, i) => (
                <li key={i} data-testid="summary-task">
                  {task.description} {time(task.time)}
                  <span className="summary-owner">
                    <span>{t("summary.who", { who: task.assignee ?? t("summary.not_stated") })}</span>
                    <span>{t("summary.due", { due: task.deadline ?? t("summary.not_stated") })}</span>
                  </span>
                </li>
              ))}
            </ul>
          ) : (
            <p className="record-note">{t("summary.none")}</p>
          )}
        </section>
        {items(t("summary.questions"), result.openQuestions)}

        <p className="record-note">
          {names.length > 0 ? `${t("summary.saved", { files: names.join(", ") })} ` : ""}
          <span className="record-path">{folder}</span>
        </p>
        {author ? <p className="record-note">{t("summary.made_by", { who: author })}</p> : null}
      </div>
    );
  }

  return (
    <div className="result">
      {issue === "summaryFailed" ? (
        <div className="record-note record-partial" data-testid="summary-failed" role="status">
          <p>{t("processing.summary_failed")}</p>
          <p>{t(`summary.reason.${item.summaryReason ?? "other"}`)}</p>
        </div>
      ) : null}
      {issue === "summaryNotConfigured" ? (
        <>
          <p className="record-note record-partial" role="status">
            {tQueue("msg.summary_not_configured", { label: item.displayLabel })}
          </p>
          {onSetUp ? (
            <div className="record-actions">
              <button type="button" className={main ? "primary" : undefined} onClick={onSetUp}>
                {t("add.fix.summary")}
              </button>
            </div>
          ) : null}
        </>
      ) : null}
      {running ? (
        <div className="record-actions">
          <button type="button" onClick={onStop}>
            {t("summary.stop")}
          </button>
          <span className="record-note">{t("summary.text_ready")}</span>
        </div>
      ) : null}

      {saved ? summaryOf(saved) : null}

      {again()}

      <button
        type="button"
        className="summary-fold"
        aria-expanded={shown}
        onClick={() => {
          setChosen(!shown);
          setJump(undefined);
        }}
      >
        {t(shown ? "summary.hide_transcript" : "summary.show_transcript")}
      </button>
      {shown ? transcript({ main: main && saved === null && !issue, jump }) : null}
    </div>
  );
}
