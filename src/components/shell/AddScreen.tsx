/** The parts of the add screen (card 96). QueuePanel keeps the state. */
import { useTranslation } from "react-i18next";
import { createPortal } from "react-dom";
import type { Blocker, FixTarget, SendLine } from "../../lib/addInput";
import type { QueueItem, Scenario } from "../../types/queue";

export function ScenarioSwitch({
  value,
  onChange,
}: {
  value: Scenario;
  onChange: (next: Scenario) => void;
}) {
  const { t } = useTranslation("shell");
  return (
    <fieldset className="scenario-switch">
      <legend className="sr-only">{t("add.scenario.label")}</legend>
      {(["text", "summary"] as const).map((name) => (
        <label key={name}>
          <input
            type="radio"
            name="scenario"
            checked={value === name}
            onChange={() => onChange(name)}
          />
          <span>{t(`add.scenario.${name}`)}</span>
        </label>
      ))}
    </fieldset>
  );
}

/** A file by its name, a link as it is. */
const addedName = (item: QueueItem) =>
  item.kind === "url" ? item.source : item.source.split(/[\\/]/).pop() || item.source;

export function AddedList({
  items,
  onRemove,
}: {
  items: readonly QueueItem[];
  onRemove: (item: QueueItem) => void;
}) {
  const { t } = useTranslation("shell");
  if (items.length === 0) return null;
  return (
    <section className="added">
      <h3 id="added-title">{t("add.added")}</h3>
      <ul aria-labelledby="added-title">
        {items.map((item) => (
          <li key={item.id}>
            <span className="added-name" title={item.source}>
              {addedName(item)}
            </span>
            <button
              type="button"
              aria-label={t("add.remove_named", { name: addedName(item) })}
              onClick={() => onRemove(item)}
            >
              {t("add.remove")}
            </button>
          </li>
        ))}
      </ul>
    </section>
  );
}

export function SendLines({ lines }: { lines: SendLine[] }) {
  const { t } = useTranslation("shell");
  return (
    <p className="send-line" data-testid="send-line">
      {lines.map((line) => t(`add.send.${line.key}`, { to: "to" in line ? line.to : "" })).join(" ")}
    </p>
  );
}

/** The reason and the way to fix it, instead of a pale button. */
export function NotReady({
  what,
  onFix,
}: {
  what: Blocker | "summary";
  onFix?: (target: FixTarget) => void;
}) {
  const { t } = useTranslation("shell");
  return (
    <div className="not-ready" role="status" data-testid="not-ready">
      <p>{t(`add.not_ready.${what}`)}</p>
      {onFix ? (
        <button type="button" onClick={() => onFix(what)}>
          {t(`add.fix.${what}`)}
        </button>
      ) : null}
    </div>
  );
}

export function DropOverlay() {
  const { t } = useTranslation("shell");
  // On the body: above the sheets of settings and help.
  return createPortal(
    <div className="drop-overlay" data-testid="drop-overlay" aria-hidden="true">
      <p>
        <strong>{t("add.overlay_title")}</strong>
        <span>{t("add.overlay_hint")}</span>
      </p>
    </div>,
    document.body,
  );
}
