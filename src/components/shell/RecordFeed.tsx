import {
  type KeyboardEvent,
  memo,
  type ReactNode,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { useTranslation } from "react-i18next";
import { feedEntries, subtaskTally, type Tally, tally } from "../../lib/jobs";
import { recordTitle } from "../../lib/queueLifecycle/queue";
import type { QueueItem } from "../../types/queue";
import { trapTab } from "../Modal";
import { shownStatus } from "./processing";
import { StatusMark, Wave } from "./StatusMark";
import { plainPath } from "../../lib/plainPath";

type ItemProps = {
  item: QueueItem;
  current: boolean;
  /** 0..100 of the running stage, when known. */
  percent: number | undefined;
  onSelect: (id: string) => void;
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
  current: boolean;
  onSelect: (id: string) => void;
};

/** A job of several records is one row (card 139). */
const FeedJob = memo(function FeedJob({ id, title, current, onSelect, ...state }: JobProps) {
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
        </span>
      </button>
    </li>
  );
});

/** One row of the feed. Memoised: typing elsewhere must not redraw 500 of them. */
const FeedItem = memo(function FeedItem({ item, current, percent, onSelect }: ItemProps) {
  const { t, i18n } = useTranslation("shell");
  const status = shownStatus(item);
  const title = recordTitle(item);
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
        <span className="feed-meta">
          {/* The open record says "error" in its head: once is enough to see. */}
          <span
            className={
              current && status === "error" ? "sr-only" : `state-label state--${status}`
            }
            data-testid={`job-status-${item.id}`}
          >
            {t(`status.${status}`)}
          </span>
          {percent !== undefined ? <span>{percent}%</span> : null}
          {item.subtasks?.length ? <JobState {...subtaskTally(item)} /> : null}
          <span className="feed-kind" data-testid="feed-kind" title={t(`feed.kind_${item.kind}`)}>
            <span aria-hidden="true">{item.kind === "url" ? "↗" : "▭"}</span>
            <span className="sr-only">{t(`feed.kind_${item.kind}`)}</span>
          </span>
          {item.createdAt ? (
            <span>{new Date(item.createdAt).toLocaleDateString(i18n.language)}</span>
          ) : null}
        </span>
      </button>
    </li>
  );
});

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
  const entries = useMemo(() => feedEntries(items), [items]);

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

  return (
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
        <div className="feed-top">
          {items.length === 0 ? null : (
            <button ref={newButton} type="button" className="feed-new" onClick={onNew}>
              <span aria-hidden="true">+ </span>
              {t("feed.new")}
            </button>
          )}
          <button type="button" className="feed-close" onClick={onClose}>
            {t("feed.close")}
          </button>
        </div>
        {items.length === 0 ? (
          <div className="feed-empty">
            <Wave />
            <p>{t("feed.empty")}</p>
            <p>{t("feed.empty_next")}</p>
            <button ref={newButton} type="button" onClick={onChooseFile}>
              {t("feed.choose_file")}
            </button>
          </div>
        ) : (
          <ul className="feed-list">
            {entries.map((entry) =>
              "job" in entry ? (
                <FeedJob
                  key={entry.key}
                  id={entry.key}
                  title={entry.job.title}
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
                />
              ),
            )}
          </ul>
        )}
        <p className="feed-hint">{t("feed.hint")}</p>
        {footer ? <div className="feed-footer">{footer}</div> : null}
      </aside>
    </>
  );
}
