import { useTranslation } from "react-i18next";
import { errorReason } from "../../lib/addInput";
import { recordTitle } from "../../lib/queueLifecycle/queue";
import { SPEECH_LANGUAGE_OPTIONS } from "../../lib/speechLanguages";
import { itemStatus, type JobProgressSnapshot, type QueueItem } from "../../types/queue";
import { JobProgressBar } from "../JobProgressBar";
import { SubtaskList } from "../SubtaskList";
import { StatusMark } from "./StatusMark";

/** Which button of the screen is the main one; the others are secondary. */
export type RecordPrimary = "continue" | "retry" | "open" | null;

function LanguageSelect({
  item,
  title,
  onChange,
}: {
  item: QueueItem;
  title: string;
  onChange: (itemId: string, language: string | null) => void;
}) {
  const { t } = useTranslation("queue");
  const fixed =
    item.acquire.status === "running" ||
    item.transcribe.status === "running" ||
    item.transcribe.status === "done" ||
    item.acquire.status === "unsupported";
  return (
    <select
      className="queue-language-select"
      aria-label={t("language.item_aria", { title })}
      value={item.language ?? ""}
      disabled={fixed}
      onChange={(event) => onChange(item.id, event.target.value || null)}
    >
      {SPEECH_LANGUAGE_OPTIONS.map(({ value, key, defaultLabel }) => (
        <option key={value || "auto"} value={value}>
          {t(`language.options.${key}`, { defaultValue: defaultLabel })}
        </option>
      ))}
    </select>
  );
}

type Props = {
  item: QueueItem;
  progress: JobProgressSnapshot | undefined;
  primary: RecordPrimary;
  retryDisabled: boolean;
  /** Continue starts a run; not while one is going or the app is not ready. */
  continueDisabled: boolean;
  briefRunning: boolean;
  showBrief: boolean;
  onContinue: () => void;
  onRetry: () => void;
  onRedo: () => void;
  onRemove: () => void;
  onOpenFile: (path: string) => void;
  onReveal: (path: string) => void;
  onBrief: () => void;
  onCancelBrief: () => void;
  onLanguageChange: (itemId: string, language: string | null) => void;
  onOpenSubtaskLink: (url: string) => void;
};

export function RecordView({
  item,
  progress,
  primary,
  retryDisabled,
  continueDisabled,
  briefRunning,
  showBrief,
  onContinue,
  onRetry,
  onRedo,
  onRemove,
  onOpenFile,
  onReveal,
  onBrief,
  onCancelBrief,
  onLanguageChange,
  onOpenSubtaskLink,
}: Props) {
  const { t, i18n } = useTranslation("shell");
  const { t: tQueue } = useTranslation("queue");
  const status = itemStatus(item);
  const subtasks = item.subtasks ?? [];
  const title = recordTitle(item);
  const heading =
    subtasks.length > 0
      ? tQueue("table.playlist_header", { title, count: subtasks.length })
      : title;

  const { acquire, transcribe } = item;
  const failedOrStopped = [acquire.status, transcribe.status].some(
    (s) => s === "error" || s === "cancelled",
  );
  const canRetry = failedOrStopped && acquire.status !== "unsupported";
  const stopped = status === "cancelled";
  const result =
    acquire.status === "done" && transcribe.status !== "pending" && transcribe.status !== "running"
      ? item.transcriptPath?.trim()
      : undefined;
  const failed = acquire.status === "error" ? acquire : transcribe;
  const error = failed.detail;
  const reason = errorReason(failed);
  const waitingTurn = acquire.status === "done" && transcribe.status === "pending";
  const shown: JobProgressSnapshot | undefined = waitingTurn
    ? { phase: "queue", message: tQueue("progress.waiting_transcription") }
    : acquire.status === "running" || transcribe.status === "running" || briefRunning
      ? progress
      : undefined;
  const button = (name: RecordPrimary) => (primary === name ? "primary" : undefined);
  const retry = canRetry ? (
    <button
      type="button"
      className={button("retry")}
      title={tQueue("subtask.retry_title")}
      aria-label={tQueue("subtask.retry_aria")}
      disabled={retryDisabled}
      onClick={onRetry}
    >
      ↻ {tQueue("load_error.retry")}
    </button>
  ) : null;

  return (
    <article className="record">
      <header className="record-head">
        <p className={`state-label state-badge state--${status}`}>
          <StatusMark status={status} />
          <span>{t(`status.${status}`)}</span>
        </p>
        <h2 data-testid="record-title">{heading}</h2>
        <p className="record-source">
          {t(`kind.${item.kind}`)} · {item.source}
          {item.createdAt ? (
            <> · {t("record.added", { date: new Date(item.createdAt).toLocaleDateString(i18n.language) })}</>
          ) : null}
        </p>
      </header>

      <div className="record-card">
        <label className="record-language">
          <span>{t("record.language")}</span>
          <LanguageSelect item={item} title={heading} onChange={onLanguageChange} />
        </label>

        {shown ? (
          <div data-testid="queue-progress-row">
            <JobProgressBar progress={shown} />
          </div>
        ) : null}

        {status === "error" ? (
          <div className="record-problem" data-testid="record-problem">
            <strong>{t("record.error_title")}</strong>
            {reason ? (
              <>
                <p>{t(`record.reason.${reason}`)}</p>
                <details>
                  <summary>{t("record.details")}</summary>
                  <p>{error}</p>
                </details>
              </>
            ) : error ? (
              <p>{error}</p>
            ) : null}
          </div>
        ) : null}
        {stopped ? <p className="record-note">{t("record.stopped_hint")}</p> : null}
        {result ? (
          <p className="record-note">
            {t("record.saved_as")} <span className="record-path">{result}</span>
          </p>
        ) : null}
        {item.summaryIssue && transcribe.status === "done" ? (
          <p className="record-note" role="status">
            {tQueue("msg.summary_not_configured", { label: heading })}
          </p>
        ) : null}
        {item.reused && transcribe.status === "done" ? (
          <div className="record-reused">
            <p>
              {t("record.reused")} {t("record.redo_hint")}
            </p>
            <button type="button" disabled={retryDisabled} onClick={onRedo}>
              {t("record.redo")}
            </button>
          </div>
        ) : null}

        {subtasks.length > 0 &&
        acquire.status === "done" &&
        (transcribe.status === "running" || transcribe.status === "error") ? (
          <div data-testid="queue-subtasks-row">
            <SubtaskList
              subtasks={subtasks}
              activeIndex={progress?.subtaskIndex}
              onOpen={onOpenSubtaskLink}
              onRetry={onRetry}
            />
          </div>
        ) : null}

        <div className="record-actions">
          {stopped ? (
            <button
              type="button"
              className={button("continue")}
              disabled={continueDisabled}
              onClick={onContinue}
            >
              {t("record.continue")}
            </button>
          ) : null}
          {stopped ? null : retry}
          {result ? (
            <>
              <button type="button" className={button("open")} onClick={() => onOpenFile(result)}>
                {tQueue("actions.open_file")}
              </button>
              <button type="button" onClick={() => onReveal(result)}>
                {tQueue("actions.show_in_folder")}
              </button>
            </>
          ) : null}
          {briefRunning ? (
            <button type="button" onClick={onCancelBrief}>
              {tQueue("btn.stop_brief")}
            </button>
          ) : showBrief && result && transcribe.status === "done" ? (
            <button type="button" onClick={onBrief}>
              {tQueue("format.brief")}
            </button>
          ) : null}
          {/* "Continue" is the way on; starting the step over is out of the way. */}
          {stopped && retry ? (
            <details className="record-more">
              <summary>{t("record.more")}</summary>
              {retry}
            </details>
          ) : null}
        </div>
      </div>

      <div className="record-remove">
        <button type="button" onClick={onRemove} title={t("record.remove_hint")}>
          {t("record.remove")}
        </button>
        <span>{t("record.remove_hint")}</span>
      </div>
    </article>
  );
}
