import { useTranslation } from "react-i18next";
import type { WorkStage } from "../../lib/entryPhase";
import type { Processing } from "./processing";

const ORDER: WorkStage[] = ["download", "recognise", "summary"];

/** Which step of the work a stage of the processing belongs to. */
export function stepOf(stage: Processing["stage"]): WorkStage {
  switch (stage) {
    case "summarising":
      return "summary";
    case "transcribing":
    case "waitingTurn":
      return "recognise";
    default:
      return "download";
  }
}

/**
 * The work as steps in one row: Download, Recognise, Summary (the last only when a summary
 * is wanted). The current step is marked; its percent is the line right under the row (card 209).
 */
export function WorkSteps({
  processing,
  withSummary,
}: {
  processing: Processing;
  withSummary: boolean;
}) {
  const { t } = useTranslation("shell");
  const steps = withSummary ? ORDER : ORDER.filter((s) => s !== "summary");
  const current = stepOf(processing.stage);
  const at = steps.indexOf(current);
  return (
    <div className="work-steps-block">
      <ol className="work-steps" data-testid="work-steps" aria-label={t("processing.steps_aria")}>
        {steps.map((step, index) => {
          const state = index < at ? "done" : index === at ? "current" : "next";
          return (
            <li
              key={step}
              data-step={step}
              data-state={state}
              aria-current={state === "current" ? "step" : undefined}
            >
              <span className="work-step-name">{t(`processing.steps.${step === "recognise" ? "transcribe" : step}`)}</span>
            </li>
          );
        })}
      </ol>
      <p className="record-note" data-testid="work-hint">
        {t("processing.keep_open")}
      </p>
    </div>
  );
}
