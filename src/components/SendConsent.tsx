import { useCallback, useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { serviceLabel } from "../lib/addInput";
import { grantSendConsent, pendingSends, type PendingSend } from "../lib/sendConsent";
import type { AppSettings } from "../types/settings";
import { Dialog } from "./Modal";
import { ServiceName } from "./ServiceName";

type Question = {
  sends: PendingSend[];
  /** Speech of what is asked about is, or was, recognised on this computer. */
  speechStays: boolean;
  answer: (allowed: boolean) => void;
  /** Refuse the sound and set up recognition on this computer instead. */
  useLocal?: () => void;
};

/**
 * Ask before a send that has no consent yet. `ensure` resolves to false when the
 * user says no; Rust refuses the send in any case without a recorded consent.
 */
export function useSendConsent(useLocal?: () => void) {
  const [question, setQuestion] = useState<Omit<Question, "useLocal"> | null>(null);

  const ensure = useCallback(
    async (
      settings: AppSettings,
      sources: string[],
      {
        summary,
        only,
        speechStays = false,
      }: {
        /** Some of these rows are to get a summary. */
        summary: boolean;
        only?: PendingSend["kind"];
        speechStays?: boolean;
      },
    ): Promise<boolean> => {
      const all = await pendingSends(settings, sources, summary);
      const sends = only ? all.filter((s) => s.kind === only) : all;
      if (sends.length === 0) return true;
      const allowed = await new Promise<boolean>((answer) =>
        setQuestion({ sends, speechStays, answer }),
      );
      setQuestion(null);
      if (!allowed) return false;
      for (const send of sends) await grantSendConsent(send.kind, send.host);
      return true;
    },
    [],
  );

  return {
    ensure,
    dialog: question ? <SendConsentDialog {...question} useLocal={useLocal} /> : null,
  };
}

/** One window for the three kinds of sending (card 100). What goes is what the
 * command answered, never a fixed text. */
function SendConsentDialog({ sends, speechStays, answer, useLocal }: Question) {
  const { t } = useTranslation("shell");
  const about = useId();
  const has = (part: PendingSend["parts"][number]) => sends.some((s) => s.parts.includes(part));
  // Said only when nothing of the recording itself goes.
  const stays = speechStays && !has("audio") && !has("frames") && !has("images");
  const local = has("audio") && useLocal;

  return (
    <Dialog
      title={t("consent.title")}
      close={t("consent.close")}
      describedBy={about}
      onClose={() => answer(false)}
    >
      <div id={about}>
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
        {stays ? <p className="modal-note">{t("consent.recording_stays")}</p> : null}
        <p className="modal-note">{t("consent.paid")}</p>
        <p className="modal-note">{t("consent.once")}</p>
      </div>
      <div className="modal-actions">
        <button
          type="button"
          onClick={() => {
            answer(false);
            if (local) local();
          }}
        >
          {t(local ? "consent.refuse_local" : "consent.refuse")}
        </button>
        <button type="button" className="primary" onClick={() => answer(true)}>
          {t("consent.allow")}
        </button>
      </div>
    </Dialog>
  );
}
