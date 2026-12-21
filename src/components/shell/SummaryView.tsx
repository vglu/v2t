/** The summary of a finished record, with its transcript under it (card 99). */
import { type ReactNode, useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { sendLines, serviceLabel } from "../../lib/addInput";
import { loadSummary, type SavedSummary, summaryMarkdown } from "../../lib/briefResult";
import { briefServiceReady, isLocalAddress } from "../../lib/briefService";
import { nameAndFolder } from "../../lib/transcriptText";
import type { QueueItem } from "../../types/queue";
import type { AppSettings } from "../../types/settings";
import { plainPath } from "../../lib/plainPath";
import { ActionMenu } from "./ActionMenu";
import type { Jump } from "./ResultText";

const TICK_MS = 2000;

/** What the transcript under the summary is given. */
export type TranscriptSlot = { main: boolean; jump?: Jump };

/** What is saved of the summary, for the state in the head of the record. */
export type SummaryKept = "none" | "incomplete" | "whole";

type Copied = { what: "summary" | "tasks" | "markdown"; ok: boolean; fresh: boolean };

/** What the summary lacks, by the keys of `summary.lacks`. */
const lacksOf = ({ incomplete }: SavedSummary["result"]) =>
  [
    incomplete.withoutFrames ? ("frames" as const) : null,
    incomplete.transcriptGaps ? ("gaps" as const) : null,
    incomplete.missingParts.includes("markdown") ? ("markdown" as const) : null,
  ].filter((lack) => lack !== null);

type Props = {
  item: QueueItem;
  /** The transcript the summary was made from. */
  path: string;
  settings: AppSettings;
  /** This screen holds the one main action. */
  main: boolean;
  running: boolean;
  /** Stops the summary being written. */
  onStop: () => void;
  onRepeat: () => void;
  onSetUp?: () => void;
  onOpenFile: (path: string) => void;
  onReveal: (path: string) => void;
  transcript: (slot: TranscriptSlot) => ReactNode;
  /** False where the text has its own tab (card 212): no fold of the text here. */
  showText?: boolean;
  /** Said once the disk has answered. */
  onKept: (kept: SummaryKept) => void;
  /** Where the text has its own tab: a time mark leads there (card 213). */
  onShowInText?: (jump: Jump) => void;
};

export function SummaryView({
  item,
  path,
  settings,
  main,
  running,
  onStop,
  onRepeat,
  onSetUp,
  onOpenFile,
  onReveal,
  transcript,
  showText = true,
  onKept,
  onShowInText,
}: Props) {
  const { t } = useTranslation("shell");
  const { t: tQueue } = useTranslation("queue");
  // Undefined: not asked yet. Null: there is none.
  const [saved, setSaved] = useState<SavedSummary | null>();
  const [copied, setCopied] = useState<Copied | null>(null);
  // Null: the user has not chosen; without a summary the text is shown.
  const [chosen, setChosen] = useState<boolean | null>(null);
  const [jump, setJump] = useState<Jump>();
  const asked = useRef(0);

  const load = useCallback(() => {
    const ask = ++asked.current;
    void loadSummary(path).then((answer) => {
      if (ask === asked.current) setSaved(answer);
    });
  }, [path]);

  // Read again when a repeat ends, and on return to the window.
  useEffect(() => {
    load();
    window.addEventListener("focus", load);
    return () => {
      asked.current += 1;
      window.removeEventListener("focus", load);
    };
  }, [load, running]);

  // The tick goes; what is on the clipboard stays said.
  useEffect(() => {
    if (!copied?.ok || !copied.fresh) return;
    const timer = window.setTimeout(() => setCopied({ ...copied, fresh: false }), TICK_MS);
    return () => window.clearTimeout(timer);
  }, [copied]);

  const kept: SummaryKept | undefined =
    saved === undefined
      ? undefined
      : saved === null
        ? "none"
        : lacksOf(saved.result).length > 0
          ? "incomplete"
          : "whole";
  useEffect(() => {
    if (kept) onKept(kept);
  }, [kept, onKept]);

  const issue = running ? undefined : item.summaryIssue;
  const shown = chosen ?? saved === null;
  const ready = briefServiceReady(settings);
  const to = ready
    ? sendLines(settings, [], true).find((line) => line.key === "summaryGoes")
    : undefined;
  const service = to && "to" in to ? to.to.name : undefined;

  function copy(what: Copied["what"], words: string) {
    setCopied(null);
    new Promise<void>((resolve) => resolve(navigator.clipboard.writeText(words))).then(
      () => setCopied({ what, ok: true, fresh: true }),
      () => setCopied({ what, ok: false, fresh: true }),
    );
  }

  const repeat = (primary: boolean) => (
    <div className="summary-repeat">
      {/* Before the button: it is read before it is pressed. */}
      <p className="summary-cloud" id="summary-repeat-note" data-testid="summary-repeat-note">
        {t("summary.again_note")}
        {service
          ? ` ${t(item.briefVideo ? "summary.again_sends_frames" : "summary.again_sends", {
              to: service,
            })}`
          : ready
            ? ` ${t("add.send.summaryStays")}`
            : ""}
      </p>
      <button
        type="button"
        className={primary ? "primary" : undefined}
        aria-describedby="summary-repeat-note"
        onClick={onRepeat}
      >
        {t("summary.again")}
      </button>
    </div>
  );

  /** The one way to ask for the summary, in the words that fit the state. */
  function again() {
    if (running || issue === "summaryNotConfigured") return null;
    // A failure is known from the record itself, before the disk is asked.
    if (issue === "summaryFailed") return repeat(main);
    if (saved === undefined) return null;
    // A summary that is kept has its repeat in the "⋯" list of the screen.
    if (saved) return null;
    return (
      <div className="summary-repeat">
        <button type="button" aria-describedby="summary-repeat-note" onClick={onRepeat}>
          {t("result.summary")}
        </button>
        <p className="record-note" id="summary-repeat-note">
          {t("result.summary_note")}
          {service ? ` ${t("result.summary_sends", { to: service })}` : ""}
        </p>
      </div>
    );
  }

  const time = (value: string | null) => {
    if (!value) return null;
    const timed = saved?.files.timed;
    // A mark that leads nowhere is plain time, not a link.
    return timed && (showText || onShowInText) ? (
      <button
        type="button"
        className="summary-time"
        aria-label={t("summary.show_at", { time: value })}
        onClick={() => {
          const next = { time: value, timed, seq: (jump?.seq ?? 0) + 1 };
          if (showText) {
            setChosen(true);
            setJump(next);
          } else onShowInText?.(next);
        }}
      >
        {value}
      </button>
    ) : (
      <span className="summary-time-plain">{value}</span>
    );
  };

  const items = (title: string, list: Array<{ text: string; time: string | null }>) => (
    <section>
      <h3>{title}</h3>
      {list.length > 0 ? (
        <ul>
          {list.map((entry, i) => (
            <li key={i}>
              {entry.text} {time(entry.time)}
            </li>
          ))}
        </ul>
      ) : (
        <p className="record-note">{t("summary.none")}</p>
      )}
    </section>
  );

  /** A copy button; the tick shows on the one that was pressed. */
  const copyButton = (what: "summary" | "tasks", words: string, more: object) => (
    <button type="button" onClick={() => copy(what, words)} {...more}>
      {copied?.ok && copied.fresh && copied.what === what ? (
        <>
          <span aria-hidden="true">✓ </span>
          {t("result.copied")}
        </>
      ) : (
        t(what === "summary" ? "summary.copy" : "summary.copy_tasks")
      )}
    </button>
  );

  /** Who wrote the summary and where the text went for it: small print at the foot. */
  function madeBy({ madeBy: by, incomplete }: SavedSummary["result"]) {
    if (!by.host) return null;
    const { name } = serviceLabel(by.host);
    const frames = item.briefVideo && !incomplete.withoutFrames;
    return (
      <div className="summary-cloud" data-testid="summary-made-by">
        <p title={[by.model, by.host].filter(Boolean).join(", ")}>
          {t("summary.made_by", { who: name })}
        </p>
        <p>
          {isLocalAddress(`http://${by.host}`)
            ? t("add.send.summaryStays")
            : t(frames ? "summary.sent_frames" : "summary.sent", { to: name })}
        </p>
      </div>
    );
  }

  /** The note and the button of a repeat; before it is pressed it is read. */
  const repeatInMenu = (close: () => void) => (
    <>
      <p className="record-note" id="summary-repeat-note" data-testid="summary-repeat-note">
        {t("summary.again_note")}
        {service
          ? ` ${t(item.briefVideo ? "summary.again_sends_frames" : "summary.again_sends", {
              to: service,
            })}`
          : ready
            ? ` ${t("add.send.summaryStays")}`
            : ""}
      </p>
      <button
        type="button"
        aria-describedby="summary-repeat-note"
        onClick={() => {
          close();
          onRepeat();
        }}
      >
        {t("summary.again")}
      </button>
    </>
  );

  function summaryOf({ files, result, clipboard, tasks }: SavedSummary) {
    const lacks = lacksOf(result).map((lack) => t(`summary.lacks.${lack}`));
    const { folder } = nameAndFolder(files.data);
    const names = [files.pdf, files.markdown]
      .filter((file): file is string => Boolean(file))
      .map((file) => nameAndFolder(file).name);
    const held = copied?.ok ? copied.what : null;
    const canRepeat = !running && issue !== "summaryNotConfigured" && issue !== "summaryFailed";
    const markdown = () =>
      summaryMarkdown(result, {
        short: t("summary.short"),
        tasks: t("summary.tasks"),
        decisions: t("summary.decisions"),
        questions: t("summary.questions"),
        none: t("summary.none"),
        who: (who) => t("summary.who", { who: who ?? t("summary.not_stated") }),
        due: (due) => t("summary.due", { due: due ?? t("summary.not_stated") }),
      });
    return (
      <div className="summary-result" data-testid="summary-result">
        {/* The one thing on top that bears on trust: only when the summary is incomplete. */}
        {lacks.length > 0 ? (
          <p className="record-note record-partial" data-testid="summary-incomplete">
            {t("summary.incomplete", { what: lacks.join("; ") })}
          </p>
        ) : null}
        <div className="record-actions result-actions">
          <div className="result-copy-split">
            {copyButton("summary", clipboard, {
              className: main && !issue ? "primary result-copy" : "result-copy",
              "aria-describedby": "summary-copy-hint",
            })}
            <ActionMenu
              id="summary-copy-list"
              className="result-copy-menu"
              buttonClassName={main && !issue ? "primary result-copy-more" : "result-copy-more"}
              ariaLabel={t("result.copy_options")}
              listLabel={t("result.copy_options")}
              label={<span aria-hidden="true">▾</span>}
            >
              {(close) => (
                <>
                  {result.tasks.length > 0 ? (
                    <button
                      type="button"
                      onClick={() => {
                        close();
                        copy("tasks", tasks);
                      }}
                    >
                      {t("summary.copy_tasks_lines")}
                    </button>
                  ) : null}
                  <button
                    type="button"
                    onClick={() => {
                      close();
                      copy("markdown", markdown());
                    }}
                  >
                    {t("summary.copy_markdown")}
                  </button>
                </>
              )}
            </ActionMenu>
          </div>
          <ActionMenu
            id="summary-open-list"
            listLabel={t("summary.open")}
            label={
              <>
                {t("summary.open")} <span aria-hidden="true">▾</span>
              </>
            }
          >
            {(close) => (
              <>
                {files.pdf ? (
                  <button
                    type="button"
                    onClick={() => {
                      close();
                      onOpenFile(files.pdf!);
                    }}
                  >
                    {t("summary.open_pdf")}
                  </button>
                ) : null}
                {files.markdown ? (
                  <button
                    type="button"
                    onClick={() => {
                      close();
                      onOpenFile(files.markdown!);
                    }}
                  >
                    {t("summary.open_markdown")}
                  </button>
                ) : null}
                <button
                  type="button"
                  onClick={() => {
                    close();
                    onReveal(files.pdf ?? files.data);
                  }}
                >
                  {tQueue("actions.show_in_folder")}
                </button>
              </>
            )}
          </ActionMenu>
          {canRepeat ? (
            <ActionMenu
              id="summary-more-list"
              className="summary-more"
              ariaLabel={t("summary.actions")}
              listLabel={t("summary.actions")}
              label={<span aria-hidden="true">⋯</span>}
            >
              {repeatInMenu}
            </ActionMenu>
          ) : null}
        </div>
        <p
          className={copied && !copied.ok ? "result-copied" : "sr-only"}
          role="status"
          aria-live="polite"
        >
          {copied && !copied.ok
            ? t("result.copy_failed")
            : copied?.fresh
              ? t("result.copied")
              : ""}
        </p>

        <section>
          <h3>{t("summary.short")}</h3>
          <p>{result.summary || result.purpose || t("summary.none")}</p>
        </section>
        <section>
          <div className="summary-heading">
            <h3>{t("summary.tasks")}</h3>
            {result.tasks.length > 0
              ? copyButton("tasks", tasks, { className: "summary-copy-tasks" })
              : null}
          </div>
          {result.tasks.length > 0 ? (
            <ul>
              {result.tasks.map((task, i) => (
                <li key={i} data-testid="summary-task">
                  {task.description} {time(task.time)}
                  <span className="summary-owner">
                    <span>{t("summary.who", { who: task.assignee ?? t("summary.not_stated") })}</span>
                    <span>{t("summary.due", { due: task.deadline ?? t("summary.not_stated") })}</span>
                  </span>
                </li>
              ))}
            </ul>
          ) : (
            <p className="record-note">{t("summary.none")}</p>
          )}
        </section>
        {items(t("summary.decisions"), result.decisions)}
        {items(t("summary.questions"), result.openQuestions)}

        {/* Small print: who wrote it, where the text went, where the files are. */}
        <div className="summary-foot" data-testid="summary-foot">
          {madeBy(result)}
          <p className="record-note" id="summary-copy-hint">
            {t(held ? `summary.held_${held}` : "summary.copy_hint")}
          </p>
          <p className="record-note">
            {names.length > 0 ? `${t("summary.saved", { files: names.join(", ") })} ` : ""}
            <span className="record-path">{plainPath(folder)}</span>
          </p>
        </div>
      </div>
    );
  }

  return (
    <div className="result">
      {issue === "summaryFailed" ? (
        <div className="record-note record-partial" data-testid="summary-failed" role="status">
          <p>
            {t(
              item.summaryReason === "consent"
                ? "processing.summary_waits"
                : "processing.summary_failed",
            )}
          </p>
          <p>{t(`summary.reason.${item.summaryReason ?? "other"}`)}</p>
        </div>
      ) : null}
      {issue === "summaryNotConfigured" ? (
        <>
          <p className="record-note record-partial" role="status">
            {tQueue("msg.summary_not_configured", { label: item.displayLabel })}
          </p>
          {onSetUp ? (
            <div className="record-actions">
              <button type="button" className={main ? "primary" : undefined} onClick={onSetUp}>
                {t("add.fix.summary")}
              </button>
            </div>
          ) : null}
        </>
      ) : null}
      {running ? (
        <div className="record-actions">
          <button type="button" onClick={onStop}>
            {t("summary.stop")}
          </button>
          <span className="record-note">{t("summary.text_ready")}</span>
        </div>
      ) : null}

      {saved ? summaryOf(saved) : null}

      {again()}

      {showText ? (
        <>
          <button
            type="button"
            className="summary-fold"
            aria-expanded={shown}
            onClick={() => {
              setChosen(!shown);
              setJump(undefined);
            }}
          >
            {t(shown ? "summary.hide_transcript" : "summary.show_transcript")}
          </button>
          {shown ? transcript({ main: main && saved === null && !issue, jump }) : null}
        </>
      ) : null}
    </div>
  );
}
