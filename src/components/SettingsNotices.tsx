import { useTranslation } from "react-i18next";
import { redactSecrets } from "../lib/errorCatalog";
import type { SecretSlot } from "../types/settings";
import { useErrorWords } from "./shell/ErrorBlock";

/** Stored settings were not read: say so, and that nothing will be written. */
export function SettingsLoadError({
  details,
  retrying,
  onRetry,
}: {
  /** Cause, settings file and backup path, as reported by the backend. */
  details: string;
  retrying: boolean;
  onRetry: () => void;
}) {
  const { t } = useTranslation("common");
  const words = useErrorWords()("settingsUnread");
  return (
    <div className="settings-alert settings-alert--error" role="alert" data-testid="settings-load-error">
      <strong>{words.what}</strong>
      <p>{words.kept}</p>
      <pre className="settings-alert-details">{redactSecrets(details)}</pre>
      <button
        type="button"
        className="primary"
        aria-describedby="settings-load-hint"
        disabled={retrying}
        onClick={onRetry}
      >
        {retrying ? t("settings_load.retrying") : words.button}
      </button>
      <p id="settings-load-hint">{words.hint}</p>
    </div>
  );
}

/** Shown once to whoever had cookies on "auto": it no longer reads a browser. */
export function CookiesAutoNotice({ onDismiss }: { onDismiss: () => void }) {
  const { t } = useTranslation("common");
  return (
    <div className="settings-alert" role="status" data-testid="cookies-auto-notice">
      <p>{t("cookies_notice.text")}</p>
      <button type="button" className="ghost" onClick={onDismiss}>
        {t("cookies_notice.dismiss")}
      </button>
    </div>
  );
}

export function UnreadSecretsNotice({ secrets }: { secrets: SecretSlot[] | undefined }) {
  const { t } = useTranslation("common");
  if (!secrets?.length) return null;
  const keys = secrets.map((slot) => t(`settings_load.secret.${slot}`)).join(", ");
  return (
    <div className="settings-alert" role="status" data-testid="unread-secrets-notice">
      <strong>{t("settings_load.unread_title")}</strong>
      <p>{t("settings_load.unread_body", { keys })}</p>
    </div>
  );
}
