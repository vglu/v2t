import { useTranslation } from "react-i18next";
import { redactSecrets } from "../lib/errorCatalog";
import { useErrorWords } from "./shell/ErrorBlock";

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
  const words = useErrorWords()("queueUnread");
  return (
    <div className="settings-alert settings-alert--error" role="alert" data-testid="queue-load-error">
      <strong>{words.what}</strong>
      <p>{words.kept}</p>
      <pre className="settings-alert-details">{redactSecrets(details)}</pre>
      <button
        type="button"
        className="primary"
        aria-describedby="queue-load-hint"
        disabled={retrying || retryDisabled}
        onClick={onRetry}
      >
        {retrying ? t("load_error.retrying") : words.button}
      </button>
      <p id="queue-load-hint">{words.hint}</p>
    </div>
  );
}
