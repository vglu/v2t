import { useTranslation } from "react-i18next";
import { partKey, type Processing } from "./processing";
import { Wave } from "./StatusMark";

/** The stage, how far it is when that is known, and the voice turning into a page. */
export function ProcessingPanel({ processing }: { processing: Processing }) {
  const { t } = useTranslation("shell");
  const { stage, percent, part } = processing;
  const name = t(`processing.stage.${stage}`);
  const waiting = stage === "waitingTurn";
  return (
    <div className="processing" data-testid="queue-progress-row">
      {waiting ? null : <Wave />}
      <p className="processing-line">
        <strong data-testid="processing-stage">{name}</strong>
        {part ? <span>{t(partKey(stage), part)}</span> : null}
        {percent !== undefined ? <span className="processing-percent">{percent}%</span> : null}
        {/* A part already says that work goes on. */}
        {percent === undefined && !part && !waiting ? <span>{t("processing.working")}</span> : null}
      </p>
      {waiting ? null : (
        <div
          className={
            percent === undefined ? "processing-bar processing-bar--unknown" : "processing-bar"
          }
          role="progressbar"
          aria-label={name}
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={percent}
        >
          <span
            style={percent === undefined ? undefined : { transform: `scaleX(${percent / 100})` }}
          />
        </div>
      )}
    </div>
  );
}
