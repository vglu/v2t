import { useTranslation } from "react-i18next";
import { errorReason } from "../lib/addInput";
import { redactSecrets } from "../lib/errorCatalog";
import { plainPath } from "../lib/plainPath";
import type { SubtaskState, SubtaskStatus } from "../types/queue";

type Props = {
  subtask: SubtaskState;
  /** True when this subtask is the currently downloading / transcribing item.
   * Pending rows for the active subtask render as ▶ even before the backend
   * sends an explicit `running` status (yt-dlp item event flows through the
   * progress bar; we mirror it here). */
  isActive: boolean;
  /** The record was stopped: what is not done is stopped, not waiting. */
  stopped?: boolean;
  /** Off while the record is being worked on. */
  canRetry?: boolean;
  onOpen: (url: string) => void;
  onRetry: (subtask: SubtaskState) => void;
};

type Shown = SubtaskStatus | "stopped";

const STATUS_ICON: Record<Shown, string> = {
  pending: "…",
  running: "▶",
  done: "✓",
  skipped: "⏭",
  error: "✗",
  stopped: "‖",
};

/** Distinguishes the subtitle fast-path from a Whisper transcription. The
 * backend signals it by setting `reason` to "from subs (<lang>)" on the final
 * `done` event; we swap the ✓ icon for 📝 so the user can see at a glance which
 * tracks were resolved without running Whisper. */
const SUBS_REASON_RE = /^from subs\b/i;

export function SubtaskRow({
  subtask,
  isActive,
  stopped = false,
  canRetry = true,
  onOpen,
  onRetry,
}: Props) {
  const { t } = useTranslation("queue");
  const { t: tShell } = useTranslation("shell");
  const unfinished = subtask.status === "pending" || subtask.status === "running";
  const status: Shown =
    stopped && unfinished
      ? "stopped"
      : subtask.status === "pending" && isActive
        ? "running"
        : subtask.status;
  const reason = subtask.reason?.trim();
  const fromSubs = status === "done" && reason != null && SUBS_REASON_RE.test(reason);
  const icon = fromSubs ? "📝" : (STATUS_ICON[status] ?? STATUS_ICON.pending);

  // The reason in a person's words; the backend's own text only on hover.
  const failure =
    status === "error" ? errorReason({ status: "error", attempts: 1, detail: reason }) : null;
  const why = fromSubs
    ? tShell("processing.video_reason.subtitles")
    : status === "skipped"
      ? tShell("processing.video_reason.earlier")
      : failure
        ? tShell(`record.reason.${failure}`)
        : null;

  return (
    <li
      className={`subtask-row subtask-row--${status}${fromSubs ? " subtask-row--from-subs" : ""}`}
      data-testid={`subtask-row-${subtask.index}`}
    >
      <span className="subtask-icon" aria-hidden>
        {icon}
      </span>
      <span className="subtask-index">{subtask.index}.</span>
      <button
        type="button"
        className="subtask-link"
        title={`${subtask.title}\n${subtask.originalUrl}`}
        onClick={() => onOpen(subtask.originalUrl)}
      >
        {subtask.title}
      </button>
      <span className="subtask-status">
        {tShell(`processing.video.${status}`, { defaultValue: tShell("processing.video.pending") })}
      </span>
      {why ? (
        <span className="subtask-reason" title={reason && plainPath(redactSecrets(reason))}>
          {why}
        </span>
      ) : null}
      {status === "error" && canRetry ? (
        <button
          type="button"
          className="subtask-retry"
          aria-label={t("subtask.retry_aria")}
          title={t("subtask.retry_title")}
          onClick={() => onRetry(subtask)}
        >
          {t("subtask.retry_label")}
        </button>
      ) : null}
    </li>
  );
}
