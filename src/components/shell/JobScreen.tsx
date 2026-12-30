/** The screen of a job: what was added in one go (card 139). */
import {
  type KeyboardEvent,
  memo,
  type ReactNode,
  useCallback,
  useEffect,
  useRef,
  useState,
} from "react";
import { useTranslation } from "react-i18next";
import { type Blocker, type FixTarget, sendLines } from "../../lib/addInput";
import { briefServiceReady } from "../../lib/briefService";
import { type Job, takeable, tally } from "../../lib/jobs";
import { plainPath } from "../../lib/plainPath";
import { recordTitle } from "../../lib/queueLifecycle/queue";
import { SPEECH_LANGUAGE_OPTIONS } from "../../lib/speechLanguages";
import { speechMismatch } from "../../lib/speechMismatch";
import { itemStatus, type QueueItem, type Scenario } from "../../types/queue";
import type { AppSettings } from "../../types/settings";
import { Modal } from "../Modal";
import { SendLines } from "./AddScreen";
import { SetupLine } from "./SetupLine";
import type { JobFilter } from "./jobFilter";
import { type ShownStatus, shownStatus } from "./processing";
import "./JobScreen.css";

type Props = {
  job: Job;
  settings: AppSettings;
  ytDlpAvailable: boolean;
  /** Records the user took the tick from. */
  unticked: ReadonlySet<string>;
  onTick: (ids: string[], ticked: boolean) => void;
  filter: JobFilter;
  onFilter: (next: JobFilter) => void;
  onScenario: (ids: string[], next: Scenario) => void;
  onLanguage: (ids: string[], next: string | null) => void;
  onStart: (ids: string[]) => void;
  /** The run in progress, or a summary being made, holds records of this job. */
  running: boolean;
  percents: Record<string, number | undefined>;
  onStop: (ids: string[]) => void;
  onRetryFailed: (ids: string[]) => void;
  /** Shows a result file, or the folder of results, in the file manager. */
  onReveal: (path: string) => void;
  onRemove: (ids: string[]) => void;
  /** Something is being worked on: nothing more can start. */
  busy: boolean;
  /** Why nothing at all can start. */
  blocker: Blocker | null;
  onFix?: (target: FixTarget) => void;
  /** Card 219: what the start downloads first; while it downloads there is no start. */
  download?: (button: string) => ReactNode;
  downloading?: boolean;
  onOpen: (recordId: string) => void;
  /** The row to come back to. */
  focusId?: string;
  /** What was said about the add that made this job. */
  notices?: ReactNode;
};

export function JobScreen({
  job,
  settings,
  ytDlpAvailable,
  unticked,
  onTick,
  filter,
  onFilter,
  onScenario,
  onLanguage,
  onStart,
  running,
  percents,
  onStop,
  onRetryFailed,
  onReveal,
  onRemove,
  busy,
  blocker,
  onFix,
  download,
  downloading = false,
  onOpen,
  focusId,
  notices,
}: Props) {
  const { t } = useTranslation("jobs");
  const { t: tShell } = useTranslation("shell");
  const { t: tQueue } = useTranslation("queue");
  const { records } = job;
  const title = job.title || tShell("job.files", { count: records.length });

  // A batch of the API is only watched, stopped and removed here.
  const api = records[0]?.api === true;

  // What a start can take, and what of it is ticked.
  const open = records.filter((it) => takeable(it, ytDlpAvailable));
  const taken = open.filter((it) => !unticked.has(it.id));
  const unfinished = records.filter((it) => it.transcribe.status !== "done");
  const asked = taken.length > 0 ? taken : unfinished;

  const summaryReady = briefServiceReady(settings);
  const what: Scenario =
    asked.length > 0 && asked.every((it) => it.scenario === "summary") ? "summary" : "text";
  const summarises = summaryReady && taken.some((it) => it.scenario === "summary");
  const lines = sendLines(
    settings,
    asked.map((it) => it.source),
    summaryReady && asked.some((it) => it.scenario === "summary"),
  );
  const languages = new Set(unfinished.map((it) => it.language ?? ""));
  const language = languages.size === 1 ? [...languages][0] : "mixed";
  const mismatch = speechMismatch(open);
  const languageName = (code: string) => {
    const option = SPEECH_LANGUAGE_OPTIONS.find((o) => o.value === code);
    return option ? tQueue(`language.options.${option.key}`) : code;
  };
  // Nothing ticked: the button says what it does, never "0 records".
  const startLabel =
    taken.length <= 1
      ? summarises
        ? tShell("add.make_summary")
        : tQueue("btn.start")
      : tShell(summarises ? "batch.summaries" : "batch.texts", { count: taken.length });

  const state = tally(records);
  const failed = records.filter((it) => itemStatus(it) === "error").map((it) => it.id);
  const current = records.filter(
    (it) => it.acquire.status === "running" || it.transcribe.status === "running",
  );
  // Next to a finished text when there is one, else the folder they will go to.
  const results =
    [...records].reverse().find((it) => it.transcriptPath)?.transcriptPath ?? settings.outputDir?.trim();
  const [removing, setRemoving] = useState(false);
  const openResults =
    results && (running || state.done > 0) ? (
      <button type="button" onClick={() => onReveal(results)}>
        {t("open_folder")}
      </button>
    ) : null;
  const removeJob = (
    <button type="button" onClick={() => setRemoving(true)}>
      {t("remove")}
    </button>
  );
  const progress = (
    <p className="job-tally" role="status" data-testid="job-state">
      <span>{tShell("job.progress", { done: state.done, total: state.total })}</span>
      {state.failed > 0 ? (
        <span className="state-label state--error">
          {tShell("job.failed", { count: state.failed })}
        </span>
      ) : null}
    </p>
  );

  const needle = filter.name.trim().toLowerCase();
  const shown = records.filter(
    (it) =>
      (!needle || recordTitle(it).toLowerCase().includes(needle)) &&
      (!filter.state || shownStatus(it) === filter.state),
  );
  const shownOpen = shown.filter((it) => takeable(it, ytDlpAvailable));
  const shownTicked = shownOpen.filter((it) => !unticked.has(it.id)).length;
  const headCheck = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (headCheck.current) {
      headCheck.current.indeterminate = shownTicked > 0 && shownTicked < shownOpen.length;
    }
  });

  // The pressed button goes away with its panel: the focus moves to its counterpart.
  const section = useRef<HTMLElement>(null);
  const focusNext = useRef<"job-start" | "job-stop" | null>(null);
  useEffect(() => {
    if (!focusNext.current) return;
    const next = section.current?.querySelector<HTMLButtonElement>(
      `[data-testid="${focusNext.current}"]`,
    );
    if (!next || next.disabled) return;
    next.focus();
    focusNext.current = null;
  });

  // The latest callbacks behind stable ones, so that rows stay memoised.
  const calls = useRef({ onTick, onOpen });
  calls.current = { onTick, onOpen };
  const tick = useCallback((id: string, on: boolean) => calls.current.onTick([id], on), []);
  const openRow = useCallback((id: string) => calls.current.onOpen(id), []);

  const table = useRef<HTMLTableElement>(null);
  useEffect(() => {
    if (focusId) table.current?.querySelector<HTMLElement>(`[data-open="${focusId}"]`)?.focus();
    // Once, on the way back.
  }, []);

  return (
    <section
      ref={section}
      className="job-screen"
      data-testid="job-screen"
      aria-labelledby="job-title"
    >
      <header className="job-head">
        <h2 id="job-title" title={title}>
          {title}
        </h2>
        <p>{tShell("job.records", { count: records.length })}</p>
      </header>
      {notices}

      {running ? (
        <div className="job-plan" data-testid="job-run">
          {progress}
          <progress aria-label={t("progress_label")} max={state.total} value={state.done} />
          {current.length > 0 ? (
            <p className="job-current">
              {t("now", {
                names: current
                  .map((it) => {
                    const percent = percents[it.id];
                    const name = recordTitle(it);
                    return percent === undefined ? name : `${name} (${percent}%)`;
                  })
                  .join(", "),
              })}
            </p>
          ) : null}
          <div className="job-actions">
            <button
              type="button"
              className="primary"
              data-testid="job-stop"
              onClick={() => {
                focusNext.current = "job-start";
                onStop(records.map((it) => it.id));
              }}
            >
              {t("stop")}
            </button>
            {openResults}
            {removeJob}
          </div>
        </div>
      ) : null}

      {!running && state.done + state.failed > 0 ? (
        <div className="job-result">
          {progress}
          {state.failed > 0 ? (
            <>
              <button type="button" onClick={() => onFilter({ name: "", state: "error" })}>
                {t("show_failed")}
              </button>
              {api ? null : (
                <button
                  type="button"
                  disabled={busy || blocker !== null}
                  onClick={() => onRetryFailed(failed)}
                >
                  {t("retry_failed", { count: failed.length })}
                </button>
              )}
            </>
          ) : null}
        </div>
      ) : null}

      {/* What is lacking is said also when only the failed files are left. */}
      {!running && !api && (open.length > 0 || (blocker && (blocker === "ytdlp" || failed.length > 0))) ? (
        <div className="job-plan">
          <div className="job-choices">
            <fieldset className="job-what">
              <legend>{t("what")}</legend>
              {(["text", "summary"] as const).map((name) => (
                <label key={name}>
                  <input
                    type="radio"
                    name="job-what"
                    checked={what === name}
                    disabled={busy}
                    onChange={() => onScenario(unfinished.map((it) => it.id), name)}
                  />
                  <span>{t(`what_${name}`)}</span>
                </label>
              ))}
            </fieldset>
            <label className="job-language">
              <span>{t("language")}</span>
              <select
                value={language}
                disabled={busy}
                onChange={(e) => onLanguage(unfinished.map((it) => it.id), e.target.value || null)}
              >
                {language === "mixed" ? (
                  <option value="mixed" disabled>
                    {t("language_mixed")}
                  </option>
                ) : null}
                {SPEECH_LANGUAGE_OPTIONS.map(({ value, key }) => (
                  <option key={value || "auto"} value={value}>
                    {tQueue(`language.options.${key}`)}
                  </option>
                ))}
              </select>
            </label>
          </div>
          {mismatch ? (
            <div className="language-mismatch" role="status" data-testid="language-mismatch">
              <p>{tShell("batch.mismatch", { language: languageName(mismatch.language) })}</p>
              <button
                type="button"
                disabled={busy}
                onClick={() => onLanguage(mismatch.records.map((it) => it.id), null)}
              >
                {tShell("batch.detect")}
              </button>
            </div>
          ) : null}
          {what === "summary" && !summaryReady ? <SetupLine what="summary" onFix={onFix} /> : null}
          <SendLines lines={lines} />
          {download?.(startLabel)}
          {downloading ? null : blocker ? (
            <SetupLine what={blocker} onFix={onFix} />
          ) : (
            <button
              type="button"
              className="primary job-start motion-button--start"
              data-testid="job-start"
              disabled={busy || taken.length === 0}
              onClick={() => {
                focusNext.current = "job-stop";
                onStart(taken.map((it) => it.id));
              }}
            >
              {startLabel}
            </button>
          )}
        </div>
      ) : null}

      {!running ? (
        <div className="job-actions">
          {openResults}
          {removeJob}
        </div>
      ) : null}
      {removing ? (
        <Modal
          title={t("remove_title")}
          confirm={t("remove_confirm", { count: records.length })}
          cancel={t("cancel")}
          onConfirm={() => {
            setRemoving(false);
            onRemove(records.map((it) => it.id));
          }}
          onCancel={() => setRemoving(false)}
        >
          <p>{t("remove_body", { count: records.length })}</p>
          {running ? <p>{t("remove_running")}</p> : null}
        </Modal>
      ) : null}

      <table className="job-table" ref={table}>
        <thead>
          <tr>
            <th className="job-check">
              <input
                type="checkbox"
                ref={headCheck}
                aria-label={t("select_all")}
                checked={shownOpen.length > 0 && shownTicked === shownOpen.length}
                disabled={running || shownOpen.length === 0}
                onChange={(e) => onTick(shownOpen.map((it) => it.id), e.target.checked)}
              />
            </th>
            <th>
              <ColumnFilter
                column={t("column_name")}
                label={t("filter_name", { column: t("column_name") })}
                value={filter.name}
                onApply={(name) => onFilter({ ...filter, name })}
              />
            </th>
            <th className="job-state">
              <ColumnFilter
                column={t("column_state")}
                label={t("filter_state", { column: t("column_state") })}
                value={filter.state}
                options={[
                  { value: "", text: t("any") },
                  ...[...new Set(records.map(shownStatus))].map((status) => ({
                    value: status,
                    text: tShell(`status.${status}`),
                  })),
                ]}
                onApply={(state) => onFilter({ ...filter, state: state as ShownStatus | "" })}
              />
            </th>
          </tr>
        </thead>
        <tbody>
          {shown.map((item) => (
            <Row
              key={item.id}
              item={item}
              ticked={takeable(item, ytDlpAvailable) && !unticked.has(item.id)}
              disabled={running || !takeable(item, ytDlpAvailable)}
              onTick={tick}
              onOpen={openRow}
            />
          ))}
        </tbody>
      </table>
      {shown.length === 0 ? (
        <p className="job-empty" role="status">
          {t("no_match")}
        </p>
      ) : null}
    </section>
  );
}

type RowProps = {
  item: QueueItem;
  ticked: boolean;
  disabled: boolean;
  onTick: (id: string, on: boolean) => void;
  onOpen: (id: string) => void;
};

const Row = memo(function Row({ item, ticked, disabled, onTick, onOpen }: RowProps) {
  const { t } = useTranslation("jobs");
  const { t: tShell } = useTranslation("shell");
  const status = shownStatus(item);
  const name = recordTitle(item);
  return (
    <tr data-state={status}>
      <td className="job-check">
        <input
          type="checkbox"
          aria-label={t("take", { name })}
          checked={ticked}
          disabled={disabled}
          onChange={(e) => onTick(item.id, e.target.checked)}
        />
      </td>
      <td className="job-name">
        <button
          type="button"
          data-open={item.id}
          title={plainPath(item.source)}
          onClick={() => onOpen(item.id)}
        >
          {name}
        </button>
      </td>
      <td className="job-state">
        <span className={`state-label state--${status}`}>{tShell(`status.${status}`)}</span>
      </td>
    </tr>
  );
});

/** Filtering is set in the header of the column it applies to. */
function ColumnFilter({
  column,
  label,
  value,
  options,
  onApply,
}: {
  column: string;
  /** Says the column and the condition. */
  label: string;
  value: string;
  /** "equals" over these; without them "contains". */
  options?: Array<{ value: string; text: string }>;
  onApply: (next: string) => void;
}) {
  const { t } = useTranslation("jobs");
  const [draft, setDraft] = useState<string | null>(null);
  const box = useRef<HTMLDivElement>(null);
  const head = useRef<HTMLButtonElement>(null);
  const open = draft !== null;

  useEffect(() => {
    if (!open) return;
    const outside = (event: Event) => {
      if (!box.current?.contains(event.target as Node)) setDraft(null);
    };
    document.addEventListener("pointerdown", outside);
    return () => document.removeEventListener("pointerdown", outside);
  }, [open]);

  function close() {
    setDraft(null);
    head.current?.focus();
  }

  function apply(next: string) {
    onApply(next);
    close();
  }

  function onKeyDown(event: KeyboardEvent) {
    if (event.key !== "Escape" || !open) return;
    event.stopPropagation();
    close();
  }

  return (
    <div className="column-filter" ref={box} onKeyDown={onKeyDown}>
      <button
        ref={head}
        type="button"
        className={value ? "is-on" : undefined}
        aria-label={t("filter_of", { column })}
        aria-expanded={open}
        onClick={() => setDraft(open ? null : value)}
      >
        {column}
        <span aria-hidden="true"> ▾</span>
      </button>
      {draft !== null ? (
        <form
          className="column-filter-box"
          onSubmit={(e) => {
            e.preventDefault();
            apply(draft);
          }}
        >
          <label>
            <span>{label}</span>
            {options ? (
              <select autoFocus value={draft} onChange={(e) => setDraft(e.target.value)}>
                {options.map((o) => (
                  <option key={o.value} value={o.value}>
                    {o.text}
                  </option>
                ))}
              </select>
            ) : (
              <input autoFocus value={draft} onChange={(e) => setDraft(e.target.value)} />
            )}
          </label>
          <div>
            <button type="submit">{t("apply")}</button>
            <button type="button" onClick={() => apply("")}>
              {t("reset")}
            </button>
          </div>
        </form>
      ) : null}
    </div>
  );
}
