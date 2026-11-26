import { useTranslation } from "react-i18next";

/** The stored queue was not read: say so, and that nothing will be saved. */
export function QueueLoadError({
  details,
  retrying,
  retryDisabled,
  onRetry,
}: {
  /** Cause and database path, as reported by the backend. */
  details: string;
  retrying: boolean;
  retryDisabled: boolean;
  onRetry: () => void;
}) {
  const { t } = useTranslation("queue");
  return (
    <div className="settings-alert settings-alert--error" role="alert" data-testid="queue-load-error">
      <strong>{t("load_error.title")}</strong>
      <p>{t("load_error.body")}</p>
      <pre className="settings-alert-details">{details}</pre>
      <button
        type="button"
        className="primary"
        disabled={retrying || retryDisabled}
        onClick={onRetry}
      >
        {retrying ? t("load_error.retrying") : t("load_error.retry")}
      </button>
    </div>
  );
}
