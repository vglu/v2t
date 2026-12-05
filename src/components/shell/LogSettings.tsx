/** The log block of the settings screen (card 104): the file and a copy. */
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { openSessionLog } from "../../lib/invokeSafe";

export function LogSettings({ lines }: { lines: () => string[] }) {
  const { t } = useTranslation("settings");
  const [said, setSaid] = useState<"copied" | "empty" | "unavailable" | null>(null);
  const copy = () => {
    const text = lines().join("\n");
    void navigator.clipboard.writeText(text).then(
      () => setSaid(text ? "copied" : "empty"),
      () => setSaid("unavailable"),
    );
  };
  return (
    <section className="settings-group" data-testid="settings-log" aria-label={t("screen.log.title")}>
      <h3>{t("screen.log.title")}</h3>
      <div className="setting-row">
        <button
          type="button"
          onClick={() => void openSessionLog().then((ok) => setSaid(ok ? null : "unavailable"))}
        >
          {t("screen.log.open")}
        </button>
        <button type="button" onClick={copy}>
          {t("screen.log.copy")}
        </button>
      </div>
      <p role="status" className="hint">
        {said ? t(`screen.log.${said}`) : ""}
      </p>
      <p className="hint">{t("screen.log.hint")}</p>
    </section>
  );
}
