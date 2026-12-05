/** The parts of the add screen (card 96). QueuePanel keeps the state. */
import { Fragment } from "react";
import { useTranslation } from "react-i18next";
import { createPortal } from "react-dom";
import type { Blocker, FixTarget, SendLine } from "../../lib/addInput";
import type { ExpandMediaPathsResult } from "../../lib/invokeSafe";
import type { QueueItem, Scenario } from "../../types/queue";
import { ServiceName } from "../ServiceName";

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

/** What the two ways give, shown while there is no record. Made-up, not the user's. */
export function ExampleCards() {
  const { t } = useTranslation("shell");
  return (
    <section className="examples" data-testid="examples" aria-labelledby="examples-title">
      <h3 id="examples-title">{t("examples.title")}</h3>
      <p>{t("examples.note")}</p>
      <article>
        <h4>{t("examples.text_title")}</h4>
        <p>{t("examples.text_sample")}</p>
      </article>
      <article>
        <h4>{t("examples.summary_title")}</h4>
        <p>{t("examples.summary_sample")}</p>
        <p>
          <strong>{t("examples.tasks_title")}</strong>
        </p>
        <ul>
          <li>{t("examples.task_one")}</li>
          <li>{t("examples.task_two")}</li>
        </ul>
      </article>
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

/** Stands in a translated sentence where the service goes. */
const HERE = "\u0000";

export function SendLines({ lines }: { lines: SendLine[] }) {
  const { t } = useTranslation("shell");
  return (
    <p className="send-line" data-testid="send-line">
      {lines.map((line) => {
        const [before, after] = t(`add.send.${line.key}`, { to: HERE }).split(HERE);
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
