/** Card 138: a start of several records that sends something asks every time,
 * on top of the consent to send. */
import { useCallback, useState } from "react";
import { useTranslation } from "react-i18next";
import type { SendLine } from "../lib/addInput";
import { Dialog } from "./Modal";
import { SendLines } from "./shell/AddScreen";

export type BatchAnswer = "cancel" | "textsOnly" | "send";

type Question = {
  count: number;
  lines: SendLine[];
  answer: (answer: BatchAnswer) => void;
  /** Summaries are the only thing sent, and the run can do without them. */
  textsOnly: boolean;
};

export function useBatchConfirm() {
  const [question, setQuestion] = useState<Question | null>(null);

  const ask = useCallback(async (count: number, lines: SendLine[], textsOnly: boolean) => {
    const answer = await new Promise<BatchAnswer>((answer) =>
      setQuestion({ count, lines, textsOnly, answer }),
    );
    setQuestion(null);
    return answer;
  }, []);

  return { ask, dialog: question ? <BatchDialog {...question} /> : null };
}

function BatchDialog({ count, lines, textsOnly, answer }: Question) {
  const { t } = useTranslation("shell");
  return (
    <Dialog title={t("batch.title", { count })} onClose={() => answer("cancel")}>
      <SendLines lines={lines} />
      <div className="modal-foot">
        <div className="modal-actions">
          <button type="button" onClick={() => answer("cancel")}>
            {t("batch.cancel")}
          </button>
          {textsOnly ? (
            <button type="button" onClick={() => answer("textsOnly")}>
              {t("batch.texts_only")}
            </button>
          ) : null}
          <button type="button" className="primary" onClick={() => answer("send")}>
            {t("batch.send", { count })}
          </button>
        </div>
      </div>
    </Dialog>
  );
}
