/**
 * The "Licenses" section of the settings (card 118), beside the section of components. It works
 * without the network and without the backend: the list and the texts are built into the program
 * (`lib/licenses`). An address of the sources opens in the system browser, only https.
 */
import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { isOpenableSource, licenseEntries, type LicenseEntry } from "../../lib/licenses";

export function LicensesSection() {
  const { t } = useTranslation("settings");
  const entries = useMemo(licenseEntries, []);
  const [openError, setOpenError] = useState<string | null>(null);

  async function openSource(url: string) {
    setOpenError(null);
    if (!isOpenableSource(url)) return;
    try {
      const { openUrl } = await import("@tauri-apps/plugin-opener");
      await openUrl(url);
    } catch (e) {
      const message = e instanceof Error ? e.message : String(e);
      setOpenError(t("licenses.open_failed", { message }));
    }
  }

  const row = (e: LicenseEntry) => (
    <li className="license-row" data-testid={`license-${e.name}`} key={e.name}>
      <h4>{e.title}</h4>
      <dl className="license-facts">
        <div>
          <dt>{t("licenses.version")}</dt>
          <dd>{e.version === "unknown" ? t("licenses.version_unknown") : e.version}</dd>
        </div>
        <div>
          <dt>{t("licenses.license")}</dt>
          <dd>{e.license}</dd>
        </div>
        <div>
          <dt>{t("licenses.source")}</dt>
          <dd className="license-url">{e.sourceUrl}</dd>
        </div>
      </dl>
      {isOpenableSource(e.sourceUrl) ? (
        <button
          type="button"
          aria-label={t("licenses.open_source_for", { name: e.title })}
          onClick={() => void openSource(e.sourceUrl)}
        >
          {t("licenses.open_source")}
        </button>
      ) : null}
      <details className="license-text">
        <summary>{t("licenses.text_show")}</summary>
        {e.text ? <pre>{e.text}</pre> : <p className="hint">{t("licenses.text_missing")}</p>}
      </details>
    </li>
  );

  return (
    <section className="settings-group licenses" data-testid="settings-licenses" aria-label={t("licenses.title")}>
      <details>
        <summary>
          <h3>{t("licenses.title")}</h3>
        </summary>
        <p className="hint">{t("licenses.intro")}</p>
        {openError ? (
          <p className="setting-error" role="alert">
            {openError}
          </p>
        ) : null}
        <ul className="license-list">{entries.map(row)}</ul>
        <p className="hint">{t("licenses.third_party")}</p>
      </details>
    </section>
  );
}
