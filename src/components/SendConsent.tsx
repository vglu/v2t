import { useCallback, useState } from "react";
import { useTranslation } from "react-i18next";
import { serviceLabel } from "../lib/addInput";
import { grantSendConsent, pendingSends, type PendingSend } from "../lib/sendConsent";
import type { AppSettings } from "../types/settings";
import { Modal } from "./Modal";
import { ServiceName } from "./ServiceName";

type Question = { sends: PendingSend[]; answer: (allowed: boolean) => void };

/**
 * Ask before a send that has no consent yet. `ensure` resolves to false when the
 * user says no; Rust refuses the send in any case without a recorded consent.
 */
export function useSendConsent() {
  const [question, setQuestion] = useState<Question | null>(null);

  const ensure = useCallback(
    async (
      settings: AppSettings,
      sources: string[],
      /** `summary`: some of these rows are to get one. */
      { summary, only }: { summary: boolean; only?: PendingSend["kind"] },
    ): Promise<boolean> => {
      const all = await pendingSends(settings, sources, summary);
      const sends = only ? all.filter((s) => s.kind === only) : all;
      if (sends.length === 0) return true;
      const allowed = await new Promise<boolean>((answer) => setQuestion({ sends, answer }));
      setQuestion(null);
      if (!allowed) return false;
      for (const send of sends) await grantSendConsent(send.kind, send.host);
      return true;
    },
    [],
  );

  return { ensure, dialog: question ? <SendConsentDialog {...question} /> : null };
}

function SendConsentDialog({ sends, answer }: Question) {
  const { t } = useTranslation("shell");
  // Said only when nothing of the recording itself goes: no sound, no frames.
  const stays = !sends.some((s) => s.parts.includes("audio") || s.parts.includes("frames"));
  return (
    <Modal
      title={t("consent.title")}
      confirm={t("consent.send")}
      cancel={t("consent.cancel")}
      onConfirm={() => answer(true)}
      onCancel={() => answer(false)}
    >
      {sends.some((s) => s.kind === "summary") ? (
        <p className="modal-note">{t("consent.summary_why")}</p>
      ) : null}
      {sends.map((send) => (
        <dl className="consent-send" key={`${send.kind}:${send.host}`}>
          <dt>{t("consent.purpose")}</dt>
          <dd>{t(`consent.kind.${send.kind}`)}</dd>
          <dt>{t("consent.to")}</dt>
          <dd>
            <ServiceName service={serviceLabel(send.host)} />
          </dd>
          <dt>{t("consent.what")}</dt>
          <dd>{send.parts.map((part) => t(`consent.part.${part}`)).join(", ")}</dd>
        </dl>
      ))}
      <p className="modal-note">
        {stays ? <>{t("consent.recording_stays")} </> : null}
        {t("consent.once")}
      </p>
    </Modal>
  );
}
