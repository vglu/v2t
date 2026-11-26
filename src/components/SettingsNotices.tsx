import { useTranslation } from "react-i18next";
import type { SecretSlot } from "../types/settings";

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
  return (
    <div className="settings-alert settings-alert--error" role="alert" data-testid="settings-load-error">
      <strong>{t("settings_load.error_title")}</strong>
      <p>{t("settings_load.error_body")}</p>
      <pre className="settings-alert-details">{details}</pre>
      <button type="button" className="primary" disabled={retrying} onClick={onRetry}>
        {retrying ? t("settings_load.retrying") : t("settings_load.retry")}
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
