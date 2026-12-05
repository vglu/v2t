/** "Where the text goes": what was allowed, and the way to take it back. */
import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { serviceLabel } from "../lib/addInput";
import { listSendConsents, revokeSendConsent, type SendConsent } from "../lib/sendConsent";
import { ServiceName } from "./ServiceName";

export function SendConsents() {
  const { t } = useTranslation("shell");
  /** `null`: not read yet. */
  const [list, setList] = useState<SendConsent[] | null>(null);
  const [failed, setFailed] = useState(false);

  const read = useCallback(async () => setList(await listSendConsents()), []);
  useEffect(() => {
    void read();
  }, [read]);

  async function revoke({ kind, host }: SendConsent) {
    setFailed(false);
    try {
      await revokeSendConsent(kind, host);
    } catch {
      setFailed(true);
    }
    await read();
  }

  return (
    <div className="send-consents" data-testid="send-consents">
      <p className="settings-section-title">{t("consents.title")}</p>
      <p className="hint">{t("consents.hint")}</p>
      {list?.length === 0 ? <p className="hint">{t("consents.none")}</p> : null}
      <ul>
        {list?.map((consent) => {
          const service = serviceLabel(consent.host);
          const what = t(`consent.kind.${consent.kind}`);
          return (
            <li key={`${consent.kind}:${consent.host}`}>
              <span>
                <ServiceName service={service} /> — {what}
              </span>
              <button
                type="button"
                className="ghost"
                aria-label={t("consents.revoke_named", { what, to: service.name })}
                onClick={() => void revoke(consent)}
              >
                {t("consents.revoke")}
              </button>
            </li>
          );
        })}
      </ul>
      {failed ? <p role="alert">{t("consents.failed")}</p> : null}
    </div>
  );
}
