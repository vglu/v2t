import {
  Fragment,
  type KeyboardEvent,
  memo,
  type ReactNode,
  type Ref,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import { isActiveApiItem } from "../../lib/apiJobs";
import { dayOf, groupFeed } from "../../lib/feedGroups";
import { type FeedEntry, feedEntries, subtaskTally, type Tally, tally } from "../../lib/jobs";
import { entryPhase, summaryStateOf } from "../../lib/entryPhase";
import { findRecord, type RecordDoc } from "../../lib/record/record";
import { recordTitle } from "../../lib/queueLifecycle/queue";
import type { QueueItem } from "../../types/queue";
import { trapTab } from "../Modal";
import { StatusMark, Wave } from "./StatusMark";
import { plainPath } from "../../lib/plainPath";
import { ActionMenu } from "./ActionMenu";
import { DeleteRecord } from "./DeleteRecord";

type ItemProps = {
  item: QueueItem;
  current: boolean;
  /** 0..100 of the running stage, when known. */
  percent: number | undefined;
  onSelect: (id: string) => void;
  /** Card 208: the "⋯" of the row. */
  onReveal: (path: string) => void;
  onDelete: (item: QueueItem) => void;
};

/** "17 of 123 done · 1 failed", for a job and for the videos of a playlist. */
function JobState({ total, done, failed, running }: Tally) {
  const { t } = useTranslation("shell");
  const untouched = done + failed + running === 0;
  return (
    <>
      <span>{untouched ? t("job.not_started") : t("job.progress", { done, total })}</span>
      {failed > 0 ? (
        <span className="state-label state--error">{t("job.failed", { count: failed })}</span>
      ) : null}
    </>
  );
}

type JobProps = Tally & {
  id: string;
  title: string | undefined;
  /** Card 220: submitted through the REST API. */
  api: boolean;
  current: boolean;
  onSelect: (id: string) => void;
};

/** A job of several records is one row (card 139). */
const FeedJob = memo(function FeedJob({ id, title, api, current, onSelect, ...state }: JobProps) {
  const { t } = useTranslation("shell");
  const { total, done, failed, running } = state;
  const name = title || t("job.files", { count: total });
  const status = running ? "running" : failed ? "error" : done === total ? "done" : "pending";
  return (
    <li className="feed-row" data-testid="queue-row">
      <button
        type="button"
        className="feed-item"
        data-record={id}
        aria-current={current ? "true" : undefined}
        title={name}
        onClick={() => onSelect(id)}
      >
        <span className={`feed-glyph state--${status}`}>
          <StatusMark status={status} />
        </span>
        <span className="feed-title">{name}</span>
        <span className="feed-meta">
          <span>{t("job.records", { count: total })}</span>
          <JobState {...state} />
          {api ? <ApiMark /> : null}
        </span>
      </button>
    </li>
  );
});

function ApiMark() {
  const { t } = useTranslation("shell");
  return (
    <span className="feed-summary-mark" title={t("api.mark_title")}>
      {t("api.mark")}
    </span>
  );
}

/** "today", "yesterday" or the date, for the second line of a row. */
function useWhen() {
  const { t, i18n } = useTranslation("shell");
  return (createdAt: number | undefined) => {
    if (!createdAt) return null;
    const day = dayOf(createdAt, Date.now());
    if (day === "today") return t("feed.when_today");
    if (day === "yesterday") return t("feed.when_yesterday");
    return new Date(createdAt).toLocaleDateString(i18n.language);
  };
}

/** One row of the feed. Memoised: typing elsewhere must not redraw 500 of them. */
const FeedItem = memo(function FeedItem({
  item,
  current,
  percent,
  onSelect,
  onReveal,
  onDelete,
}: ItemProps) {
  const { t } = useTranslation("shell");
  const when = useWhen();
  const phase = entryPhase(item, summaryStateOf(item));
  const status = phase.shown;
  const title = recordTitle(item);
  const second = percent !== undefined ? `${percent}%` : when(item.createdAt);
  return (
    <li className="feed-row" data-testid="queue-row">
      <button
        type="button"
        className="feed-item"
        data-record={item.id}
        aria-current={current ? "true" : undefined}
        title={`${title}\n${plainPath(item.source)}`}
        onClick={() => onSelect(item.id)}
      >
        <span className={`feed-glyph state--${status}`}>
          <StatusMark status={status} />
        </span>
        <span className="feed-title">{title}</span>
        <span className="feed-meta" data-testid="feed-meta">
          {/* The open record says "error" in its head: once is enough to see. */}
          <span
            className={
              current && status === "error" ? "sr-only" : `state-label state--${status}`
            }
            data-testid={`job-status-${item.id}`}
          >
            {t(`status.${status}`)}
          </span>
          {second ? (
            <>
              <span aria-hidden="true">·</span>
              <span>{second}</span>
            </>
          ) : null}
          {item.subtasks?.length ? <JobState {...subtaskTally(item)} /> : null}
          {item.api ? <ApiMark /> : null}
          {phase.summary === "ready" ? (
            <span className="feed-summary-mark">{t("feed.summary_mark")}</span>
          ) : null}
          <span className="feed-kind" data-testid="feed-kind" title={t(`feed.kind_${item.kind}`)}>
            <span aria-hidden="true">{item.kind === "url" ? "↗" : "▭"}</span>
            <span className="sr-only">{t(`feed.kind_${item.kind}`)}</span>
          </span>
        </span>
      </button>
      <ActionMenu
        id={`feed-row-menu-${item.id}`}
        className="feed-row-menu"
        label={<span aria-hidden="true">⋯</span>}
        ariaLabel={t("feed.menu_row")}
        listLabel={t("feed.menu_row")}
      >
        {(close) => (
          <>
            {item.transcriptPath ? (
              <button
                type="button"
                onClick={() => {
                  close();
                  onReveal(item.transcriptPath!);
                }}
              >
                {t("feed.open_folder")}
              </button>
            ) : null}
            <button
              type="button"
              onClick={() => {
                close();
                onDelete(item);
              }}
            >
              {t("feed.delete_row")}
            </button>
          </>
        )}
      </ActionMenu>
    </li>
  );
});

/** The one "Delete" dialog of a record, asked from the feed. It finds the stored record first. */
function RowDelete({
  item,
  stamps,
  onRemove,
  onDismiss,
}: {
  item: QueueItem;
  stamps: boolean;
  onRemove: (item: QueueItem) => void;
  onDismiss: () => void;
}) {
  const { t } = useTranslation("shell");
  const [found, setFound] = useState<{ doc?: RecordDoc } | null>(null);
  useEffect(() => {
    let alive = true;
    if (!item.transcriptPath) {
      setFound({});
      return;
    }
    void findRecord(item.id, item.transcriptPath).then((answer) => {
      if (alive) setFound({ doc: answer.doc?.id ? answer.doc : undefined });
    });
    return () => {
      alive = false;
    };
  }, [item]);
  if (!found) return null;
  return (
    <DeleteRecord
      record={found.doc}
      stops={isActiveApiItem(item)}
      stamps={stamps}
      speakerLabel={t("transcript.speaker", { n: "{n}" })}
      lostLabel={t("transcript.lost", { from: "{from}", to: "{to}" })}
      onRemove={() => onRemove(item)}
      asked={{ dismiss: onDismiss }}
    />
  );
}

/** One of the places at the foot of the left column: Components, Settings, Help. */
export type FrameNavItem = {
  key: string;
  label: string;
  testId: string;
  onClick: () => void;
  /** The screen it opened is on show. */
  current?: boolean;
  buttonRef?: Ref<HTMLButtonElement>;
  /** A mark on the place and what it says (card 205): something is missing or has an update. */
  mark?: string;
};

type Props = {
  items: readonly QueueItem[];
  selectedId: string | null;
  percents: Record<string, number | undefined>;
  onSelect: (id: string) => void;
  onNew: () => void;
  /** The one thing to do while there is no record. */
  onChooseFile: () => void;
  /** Below 760px the feed is a sheet over the screen. */
  open: boolean;
  onClose: () => void;
  footer?: ReactNode;
  /** The name of the app, over the feed (the frame of the app, card 204). */
  brand?: ReactNode;
  /** Places at the foot of the column, under the feed. */
  nav?: readonly FrameNavItem[];
  /** Card 220: how many jobs of the API are in work, wait and are done. */
  queueNote?: ReactNode;
  /** The column of the frame the feed stands in; without it the feed stays where it is rendered. */
  host?: HTMLElement | null;
  /** Card 208: the "⋯" of a row opens the folder of the text. */
  onReveal: (path: string) => void;
  /** Card 208: a record chosen for deletion in the common dialog has gone from the list. */
  onRemove: (item: QueueItem) => void;
  stamps: boolean;
  /** The mass actions in the "⋯" of the head. */
  onClearDone: () => void;
  onClearAll: () => void;
  /** Something is finished and can be cleared. */
  hasFinished: boolean;
  /** A retry is going on: clearing waits. */
  clearBusy?: boolean;
};

/** Below this width the feed is a sheet over the screen (same as the CSS breakpoint). */
const NARROW = "(max-width: 759.98px)";

/** Whether the window is narrow; a test environment without `matchMedia` counts as narrow. */
function useNarrow(): boolean {
  const query = () => typeof window.matchMedia !== "function" || window.matchMedia(NARROW).matches;
  const [narrow, setNarrow] = useState(query);
  useEffect(() => {
    if (typeof window.matchMedia !== "function") return;
    const list = window.matchMedia(NARROW);
    const update = () => setNarrow(list.matches);
    update();
    list.addEventListener("change", update);
    return () => list.removeEventListener("change", update);
  }, []);
  return narrow;
}

export function RecordFeed({
  items,
  selectedId,
  percents,
  onSelect,
  onNew,
  onChooseFile,
  open,
  onClose,
  footer,
  brand,
  nav,
  host,
  queueNote,
  onReveal,
  onRemove,
  stamps,
  onClearDone,
  onClearAll,
  hasFinished,
  clearBusy,
}: Props) {
  const { t } = useTranslation("shell");
  const sheet = useRef<HTMLElement>(null);
  // Only a sheet over the screen is a modal window; beside the screen it is a plain list.
  const narrow = useNarrow();
  const modal = narrow && open;
  const newButton = useRef<HTMLButtonElement>(null);

  // A wide window has no sheet: close it, so that it does not come back by itself when narrow again.
  useEffect(() => {
    if (!narrow && open) onClose();
  }, [narrow, open, onClose]);

  // The sheet takes the focus and gives it back to whatever opened it.
  useEffect(() => {
    if (!open) return;
    const opener = document.activeElement as HTMLElement | null;
    newButton.current?.focus();
    return () => opener?.focus?.();
  }, [open]);

  // The latest callback behind a stable one, so that rows stay memoised.
  const selectRef = useRef(onSelect);
  selectRef.current = onSelect;
  const select = useCallback((id: string) => selectRef.current(id), []);
  const [query, setQuery] = useState("");
  const [deleting, setDeleting] = useState<QueueItem | null>(null);
  const revealRef = useRef(onReveal);
  revealRef.current = onReveal;
  const reveal = useCallback((path: string) => revealRef.current(path), []);
  const all = useMemo(() => feedEntries(items), [items]);
  // The search looks at the name of the record only, not at its source or state.
  const found = useMemo(() => {
    const needle = query.trim().toLocaleLowerCase();
    if (!needle) return all;
    const named = (item: QueueItem) => recordTitle(item).toLocaleLowerCase().includes(needle);
    return all.filter((entry) =>
      "job" in entry
        ? (entry.job.title ?? "").toLocaleLowerCase().includes(needle) ||
          entry.job.records.some(named)
        : named(entry.item),
    );
  }, [all, query]);
  const groups = useMemo(() => groupFeed(found, Date.now()), [found]);
  // The arrows go through the feed in the order it is shown.
  const entries = useMemo(() => groups.flatMap((group) => group.entries), [groups]);

  function onKeyDown(event: KeyboardEvent<HTMLElement>) {
    if (modal && event.key === "Escape") {
      event.stopPropagation();
      onClose();
      return;
    }
    if (modal && sheet.current) trapTab(event, sheet.current);
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    const from = (event.target as HTMLElement).dataset.record;
    const index = entries.findIndex((it) => it.key === from);
    if (index < 0) return;
    event.preventDefault();
    const next = entries[index + (event.key === "ArrowDown" ? 1 : -1)];
    if (!next) return;
    sheet.current?.querySelector<HTMLElement>(`[data-record="${next.key}"]`)?.focus();
    // In the sheet the arrows only move: choosing would close it.
    if (!modal) onSelect(next.key);
  }

  const renderEntry = (entry: FeedEntry) =>
    "job" in entry ? (
      <FeedJob
        key={entry.key}
        id={entry.key}
        title={entry.job.title}
        api={entry.job.records[0].api === true}
        {...tally(entry.job.records)}
        current={entry.key === selectedId}
        onSelect={select}
      />
    ) : (
      <FeedItem
        key={entry.key}
        item={entry.item}
        current={entry.key === selectedId}
        percent={percents[entry.key]}
        onSelect={select}
        onReveal={reveal}
        onDelete={setDeleting}
      />
    );

  const column = (
    <>
      {open ? <div className="sheet-scrim" data-testid="sheet-scrim" onClick={onClose} /> : null}
      <aside
        ref={sheet}
        id="record-feed"
        className={open ? "feed feed--open" : "feed"}
        aria-label={t("feed.label")}
        role={modal ? "dialog" : undefined}
        aria-modal={modal ? "true" : undefined}
        onKeyDown={onKeyDown}
      >
        {brand}
        <div className="feed-top">
          {items.length === 0 ? null : (
            <button ref={newButton} type="button" className="feed-new" onClick={onNew}>
              <span aria-hidden="true">+ </span>
              {t("feed.new")}
            </button>
          )}
          {items.length === 0 ? null : (
            <ActionMenu
              id="feed-head-menu"
              className="feed-head-menu"
              label={<span aria-hidden="true">⋯</span>}
              ariaLabel={t("feed.menu_list")}
              listLabel={t("feed.menu_list")}
            >
              {(close) => (
                <>
                  <button
                    type="button"
                    disabled={!hasFinished || clearBusy}
                    onClick={() => {
                      close();
                      onClearDone();
                    }}
                  >
                    {t("feed.clear_finished")}
                  </button>
                  <button
                    type="button"
                    disabled={clearBusy}
                    onClick={() => {
                      close();
                      onClearAll();
                    }}
                  >
                    {t("feed.clear_all")}
                  </button>
                </>
              )}
            </ActionMenu>
          )}
          <button type="button" className="feed-close" onClick={onClose}>
            {t("feed.close")}
          </button>
        </div>
        {items.length === 0 ? null : (
          <div className="feed-search">
            <label htmlFor="feed-search-input">{t("feed.search_label")}</label>
            <input
              id="feed-search-input"
              type="search"
              value={query}
              autoComplete="off"
              onChange={(e) => setQuery(e.target.value)}
            />
          </div>
        )}
        {queueNote}
        {items.length === 0 ? (
          <div className="feed-empty">
            <Wave />
            <p>{t("feed.empty")}</p>
            <p>{t("feed.empty_next")}</p>
            <button ref={newButton} type="button" onClick={onChooseFile}>
              {t("feed.choose_file")}
            </button>
            <p className="feed-hint">{t("feed.hint")}</p>
          </div>
        ) : found.length === 0 ? (
          <p className="feed-none" role="status">
            {t("feed.search_empty")}
          </p>
        ) : (
          <ul className="feed-list">
            {groups.map((group) => (
              <Fragment key={group.name}>
                <li className="feed-heading">
                  <h3>{t(`feed.group_${group.name}`)}</h3>
                </li>
                {group.entries.map((entry) => renderEntry(entry))}
              </Fragment>
            ))}
          </ul>
        )}
        {deleting ? (
          <RowDelete
            key={deleting.id}
            item={deleting}
            stamps={stamps}
            onRemove={onRemove}
            onDismiss={() => setDeleting(null)}
          />
        ) : null}
        {footer ? <div className="feed-footer">{footer}</div> : null}
        {nav?.length ? (
          <nav className="feed-nav" aria-label={t("frame.nav")}>
            {nav.map((place) => (
              <button
                key={place.key}
                ref={place.buttonRef}
                type="button"
                className="feed-nav-item"
                data-testid={place.testId}
                aria-current={place.current ? "page" : undefined}
                onClick={() => {
                  // A sheet over the screen goes away before the screen it asked for appears.
                  if (open) onClose();
                  place.onClick();
                }}
              >
                {place.label}
                {place.mark ? (
                  <span
                    className="feed-nav-mark"
                    data-testid={`${place.key}-mark`}
                    role="img"
                    aria-label={place.mark}
                    title={place.mark}
                  />
                ) : null}
              </button>
            ))}
          </nav>
        ) : null}
      </aside>
    </>
  );
  return host ? createPortal(column, host) : column;
}
