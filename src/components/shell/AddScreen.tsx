/** The parts of the add screen (card 96). QueuePanel keeps the state. */
import { Fragment } from "react";
import { useTranslation } from "react-i18next";
import { createPortal } from "react-dom";
import type { Blocker, FixTarget, SendLine } from "../../lib/addInput";
import type { ExpandMediaPathsResult } from "../../lib/invokeSafe";
import type { QueueItem, Scenario } from "../../types/queue";
import { plainPath } from "../../lib/plainPath";
import { ServiceName } from "../ServiceName";

export function ScenarioSwitch({
  value,
  onChange,
  summaryStays,
}: {
  value: Scenario;
  onChange: (next: Scenario) => void;
  /** The summary service is on this computer. */
  summaryStays: boolean;
}) {
  const { t, i18n } = useTranslation("shell");
  // Only the catalog's own words: a catalog without them shows nothing, not English.
  const short = i18n.getResource(i18n.language, "shell", "add.scenario.summary_short") as
    | string
    | undefined;
  return (
    <fieldset className="scenario-switch">
      <legend className="sr-only">{t("add.scenario.label")}</legend>
      {(["text", "summary"] as const).map((name) => (
        <div className="scenario-way" key={name}>
          <label>
            <input
              type="radio"
              name="scenario"
              checked={value === name}
              aria-labelledby={`scenario-${name}`}
              aria-describedby={`scenario-${name}-note`}
              onChange={() => onChange(name)}
            />
            <span id={`scenario-${name}`}>{t(`add.scenario.${name}`)}</span>
          </label>
          {/* Stands for the note in a narrow low window; the note stays the description. */}
          {name === "summary" && short ? (
            <span className="scenario-short" aria-hidden="true">
              {short}
            </span>
          ) : null}
          <p id={`scenario-${name}-note`}>
            {t(
              name === "summary" && summaryStays
                ? "add.scenario.summary_note_local"
                : `add.scenario.${name}_note`,
            )}
          </p>
        </div>
      ))}
    </fieldset>
  );
}

/** What the chosen way gives, shown on the first run. Made-up, not the user's. */
export function ExampleCards({ scenario }: { scenario: Scenario }) {
  const { t } = useTranslation("shell");
  return (
    <section className="examples" data-testid="examples" aria-labelledby="examples-title">
      <h3 id="examples-title">{t("examples.title")}</h3>
      <p>{t("examples.note")}</p>
      <article>
        <h4>{t("examples.text_title")}</h4>
        {/* One line with an ellipsis in a low window. */}
        <p title={t("examples.text_sample")}>{t("examples.text_sample")}</p>
      </article>
      {scenario === "summary" ? (
        <article>
          <h4>{t("examples.summary_title")}</h4>
          <p title={t("examples.summary_sample")}>{t("examples.summary_sample")}</p>
          <p>
            <strong>{t("examples.tasks_title")}</strong>
          </p>
          <ul>
            <li>{t("examples.task_one")}</li>
            <li>{t("examples.task_two")}</li>
          </ul>
        </article>
      ) : null}
    </section>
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
            <span className="added-name" title={plainPath(item.source)}>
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

/** Stands in a translated sentence where the service goes. */
const HERE = "\u0000";

export function SendLines({ lines }: { lines: SendLine[] }) {
  const { t, i18n } = useTranslation("shell");
  // One line in a narrow window; the long sentence where a catalog has no short one.
  const short = i18n.getResource(i18n.language, "shell", "add.send.audioStaysShort") as
    | string
    | undefined;
  // "The recording is not sent" next to a service that gets the text reads as
  // a contradiction: one sentence says both.
  const stays = lines.some((line) => line.key === "audioStays");
  const textGoes = stays && lines.some((line) => line.key === "summaryGoes");
  const told = textGoes ? lines.filter((line) => line.key !== "audioStays") : lines;
  return (
    <p className="send-line" data-testid="send-line">
      {told.map((line) => {
        const key = textGoes && line.key === "summaryGoes" ? "staysTextGoes" : line.key;
        const [before, after] = t(`add.send.${key}`, { to: HERE }).split(HERE);
        if (key === "audioStays" && short && told.length === 1) {
          return (
            <Fragment key={line.key}>
              <span className="send-long">{before}</span>
              <span className="send-short">{short}</span>
            </Fragment>
          );
        }
        return (
          <Fragment key={line.key}>
            {before}
            {"to" in line ? <ServiceName service={line.to} /> : null}
            {after}{" "}
          </Fragment>
        );
      })}
    </p>
  );
}

/** What the last folder or drop left out. */
export type SkipReport = {
  /** Files of a folder that are neither video nor sound, with the first names. */
  inFolders: number;
  folderNames: string[];
  /** Files named directly. */
  names: string[];
  folderLinks: number;
  tooDeep: number;
  tooMany: boolean;
};

export function skipReport(expanded: ExpandMediaPathsResult): SkipReport | null {
  const report: SkipReport = {
    inFolders: expanded.skippedInFolders ?? 0,
    folderNames: expanded.skippedNames ?? [],
    names: expanded.skippedNonMedia.map((path) => path.split(/[\\/]/).pop() || path),
    folderLinks: expanded.skippedFolderLinks ?? 0,
    tooDeep: expanded.skippedTooDeep ?? 0,
    tooMany: expanded.tooManyFiles ?? false,
  };
  const { inFolders, names, folderLinks, tooDeep, tooMany } = report;
  return inFolders + names.length + folderLinks + tooDeep > 0 || tooMany ? report : null;
}

export function SkippedNotice({ report }: { report: SkipReport }) {
  const { t } = useTranslation("shell");
  const unnamed = report.inFolders - report.folderNames.length;
  return (
    <div className="skipped-notice" role="status" data-testid="skipped-notice">
      {report.tooMany ? <p>{t("add.too_many")}</p> : null}
      {report.inFolders > 0 ? (
        <p>{t("add.skipped_folder", { count: report.inFolders })}</p>
      ) : null}
      {report.folderLinks > 0 ? (
        <p>{t("add.skipped_links", { count: report.folderLinks })}</p>
      ) : null}
      {report.tooDeep > 0 ? <p>{t("add.skipped_deep", { count: report.tooDeep })}</p> : null}
      {report.names.length > 0 ? (
        <p>{t("add.skipped_files", { names: report.names.join(", ") })}</p>
      ) : null}
      {report.folderNames.length > 0 ? (
        <details>
          <summary>{t("add.skipped_which")}</summary>
          <ul>
            {report.folderNames.map((name, index) => (
              // Equal names may come from different folders.
              <li key={`${index}:${name}`}>{name}</li>
            ))}
          </ul>
          {unnamed > 0 ? <p>{t("add.skipped_more", { count: unnamed })}</p> : null}
        </details>
      ) : null}
    </div>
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
        // A missing summary service is not what stops the screen.
        <button
          type="button"
          className={what === "summary" ? undefined : "primary"}
          onClick={() => onFix(what)}
        >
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
