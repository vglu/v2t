/**
 * The text of a stored record (card 146): paragraphs with times and speakers,
 * only the part near the view on the page, its own search, and the panel of who
 * spoke when. The video and the player come to that panel later (card 151).
 */
import {
  type KeyboardEvent,
  memo,
  type ReactNode,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import {
  type Block,
  blockAtTime,
  blocks,
  clock,
  findMatches,
  lanes,
  type Match,
  readingRanges,
} from "../../lib/record/layout";
import type { RecordDoc } from "../../lib/record/record";
import type { Jump } from "./ResultText";
import "./RecordTranscript.css";

/** Paragraphs that come to the page or leave it together. */
const CHUNK = 20;
const PANEL_KEY = "v2t.record.sidePanel";

const panelHidden = () => {
  try {
    return localStorage.getItem(PANEL_KEY) === "0";
  } catch {
    return false;
  }
};

/** A height to hold the place of paragraphs that were never on the page. */
const guess = (all: Block[]) =>
  all.reduce((sum, block) => sum + 40 + Math.ceil(block.text.length / 70) * 28, 0);

/** `text` from `from` of its paragraph, with the found places marked. */
function marked(text: string, from: number, found: Match[], current: Match | undefined) {
  const out: ReactNode[] = [];
  let at = 0;
  for (const match of found) {
    const start = Math.max(match.from - from, at);
    const end = Math.min(match.to - from, text.length);
    if (start >= end) continue;
    out.push(
      text.slice(at, start),
      <mark key={start} className={match === current ? "cur" : undefined}>
        {text.slice(start, end)}
      </mark>,
    );
    at = end;
  }
  if (!out.length) return text;
  out.push(text.slice(at));
  return out;
}

type ParagraphProps = {
  block: Block;
  speaker: string | undefined;
  /** 0..3, the colour of the speaker. */
  tone: number;
  found: Match[] | undefined;
  current: Match | undefined;
  /** The time of the summary that points here. */
  at: boolean;
};

const Paragraph = memo(function Paragraph({ block, speaker, tone, found, current, at }: ParagraphProps) {
  // A run of speech is one paragraph of text; a lost span has a line of its own.
  const runs: Block["spans"][] = [];
  for (const span of block.spans) {
    const run = runs[runs.length - 1];
    if (run && span.phrase.kind === "speech" && run[0].phrase.kind === "speech") run.push(span);
    else runs.push([span]);
  }
  const start = block.paragraph.startMs;
  return (
    <div className={at ? "rt-para rt-at" : "rt-para"} tabIndex={at ? -1 : undefined}>
      <div className="rt-who">
        {start === null ? null : <span className="rt-time">[{clock(start)}]</span>}
        {speaker ? <strong className={`rt-tone-${tone}`}>{speaker}</strong> : null}
      </div>
      {/* A text without times is a paragraph of the file: its lines are kept. */}
      {start === null
        ? block.spans.flatMap(({ phrase, from }) =>
            readingRanges(phrase.text).map(([a, b]) => (
              <p key={`${phrase.id}:${a}`}>
                {found
                  ? marked(phrase.text.slice(a, b), from + a, found, current)
                  : phrase.text.slice(a, b)}
              </p>
            )),
          )
        : runs.map((run) => (
            <p
              key={run[0].phrase.id}
              className={run[0].phrase.kind === "lost" ? "rt-lost" : undefined}
            >
              {run.map(({ phrase, from }, i) => (
                <span key={phrase.id}>
                  {i > 0 ? marked(" ", from - 1, found ?? [], current) : null}
                  {found ? marked(phrase.text, from, found, current) : phrase.text}
                </span>
              ))}
            </p>
          ))}
    </div>
  );
});

/** What scrolls the text: the nearest ancestor that does, else the window. */
function scrollerOf(element: HTMLElement | null) {
  for (let at = element?.parentElement; at; at = at.parentElement) {
    if (/auto|scroll/.test(getComputedStyle(at).overflowY)) return at;
  }
  return null;
}

type Props = {
  doc: RecordDoc;
  jump?: Jump;
  /** The bar the search goes into; `null` until it is on the page. Without the
   * prop the search stands above the text. */
  toolsSlot?: HTMLElement | null;
};

export function RecordTranscript({ doc, jump, toolsSlot }: Props) {
  const { t } = useTranslation("shell");
  // A span that was not recognised reads in the window's words, also to the search.
  const all = useMemo(
    () =>
      blocks({
        ...doc,
        phrases: doc.phrases.map((phrase) =>
          phrase.kind === "lost" && phrase.lost
            ? {
                ...phrase,
                text: t("transcript.lost", {
                  from: clock(phrase.lost.fromMs),
                  to: clock(phrase.lost.toMs),
                }),
              }
            : phrase,
        ),
      }),
    [doc, t],
  );
  const who = useMemo(() => lanes(doc), [doc]);
  const [query, setQuery] = useState("");
  const matches = useMemo(() => findMatches(all, query), [all, query]);
  const byBlock = useMemo(() => {
    const out = new Map<number, Match[]>();
    for (const match of matches) {
      const list = out.get(match.block);
      if (list) list.push(match);
      else out.set(match.block, [match]);
    }
    return out;
  }, [matches]);
  // `turn` tells two presses apart: the only match is shown again.
  const [step, setStep] = useState({ at: 0, turn: 0 });
  const current: Match | undefined = matches[step.at];
  const jumped = useMemo(() => (jump ? blockAtTime(all, jump.time) : -1), [all, jump]);

  const [hidden, setHidden] = useState(panelHidden);
  const scroller = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLInputElement>(null);

  // Which chunks are near the view. Without the observer the first one stays.
  const [near, setNear] = useState<ReadonlySet<number>>(() => new Set([0]));
  const heights = useRef(new Map<number, number>());
  const chunks = Math.ceil(all.length / CHUNK);
  // The window changes what scrolls when it gets narrow.
  const [width, setWidth] = useState(() => window.innerWidth);
  useEffect(() => {
    const onResize = () => setWidth(window.innerWidth);
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);
  useEffect(() => {
    const text = scroller.current;
    if (!text || typeof IntersectionObserver === "undefined") return;
    const observer = new IntersectionObserver(
      (entries) => {
        setNear((before) => {
          const next = new Set(before);
          for (const entry of entries) {
            const index = Number((entry.target as HTMLElement).dataset.chunk);
            if (entry.isIntersecting) next.add(index);
            // Still drawn when it leaves: its height holds the place.
            else if (next.delete(index)) heights.current.set(index, entry.boundingClientRect.height);
          }
          return next;
        });
      },
      { root: scrollerOf(text), rootMargin: "800px 0px" },
    );
    for (const chunk of text.querySelectorAll("[data-chunk]")) observer.observe(chunk);
    return () => observer.disconnect();
  }, [chunks, width]);

  // The place asked for is drawn in the same render, then brought into view.
  const wanted = [current?.block, jumped >= 0 ? jumped : undefined].flatMap((block) =>
    block === undefined ? [] : [Math.floor(block / CHUNK)],
  );
  useLayoutEffect(() => {
    scroller.current?.querySelector("mark.cur")?.scrollIntoView?.({ block: "center" });
  }, [matches, step]);
  useLayoutEffect(() => {
    const target = scroller.current?.querySelector<HTMLElement>(".rt-at");
    target?.focus({ preventScroll: true });
    target?.scrollIntoView?.({ block: "center" });
  }, [jumped, jump]);

  // Ctrl+F searches this text: the browser's own search sees only a part of it.
  useEffect(() => {
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (!(event.ctrlKey || event.metaKey) || event.altKey || event.code !== "KeyF") return;
      // Under the settings screen this one is not to be seen.
      if (input.current?.closest('[data-view="settings"]')) return;
      // The keyboard belongs to an open window.
      if (document.querySelector('[aria-modal="true"]')) return;
      event.preventDefault();
      input.current?.focus();
      input.current?.select();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  function go(by: number) {
    if (!matches.length) return;
    setStep(({ at, turn }) => ({ at: (at + by + matches.length) % matches.length, turn: turn + 1 }));
  }

  function onSearchKey(event: KeyboardEvent<HTMLInputElement>) {
    if (event.key !== "Enter") return;
    event.preventDefault();
    go(event.shiftKey ? -1 : 1);
  }

  function togglePanel() {
    heights.current.clear();
    setHidden(!hidden);
    try {
      localStorage.setItem(PANEL_KEY, hidden ? "1" : "0");
    } catch {
      // The choice then lasts until the screen is left.
    }
  }

  const speakers = new Map(
    doc.speakers.map((speaker, i) => [
      speaker.id,
      { name: speaker.name ?? t("transcript.speaker", { n: speaker.ordinal }), tone: i % 4 },
    ]),
  );
  const panel = speakers.size > 0;

  const tools = (
    <div className="rt-tools">
      <input
        ref={input}
        type="search"
        className="rt-find"
        aria-label={t("transcript.find")}
        placeholder={t("transcript.find")}
        value={query}
        onChange={(event) => {
          setQuery(event.target.value);
          setStep(({ turn }) => ({ at: 0, turn }));
        }}
        onKeyDown={onSearchKey}
      />
      {query.trim() ? (
        <>
          <span className="rt-count" data-testid="find-count" role="status">
            {matches.length
              ? t("transcript.found", { at: step.at + 1, total: matches.length })
              : t("transcript.not_found")}
          </span>
          <button type="button" disabled={!matches.length} onClick={() => go(-1)}>
            {t("transcript.previous")}
          </button>
          <button type="button" disabled={!matches.length} onClick={() => go(1)}>
            {t("transcript.next")}
          </button>
        </>
      ) : null}
      {panel ? (
        <button
          type="button"
          className="rt-toggle"
          aria-expanded={!hidden}
          aria-controls={hidden ? undefined : "rt-panel"}
          onClick={togglePanel}
        >
          {t(hidden ? "transcript.panel_show" : "transcript.panel_hide")}
        </button>
      ) : null}
    </div>
  );

  return (
    <div className="rt">
      {toolsSlot === undefined ? tools : toolsSlot && createPortal(tools, toolsSlot)}
      {jump && jumped < 0 ? (
        <p className="record-note record-partial" role="status">
          {t("result.place_not_found")}
        </p>
      ) : null}
      <div className="rt-body">
        {panel && !hidden ? (
          <aside className="rt-side" id="rt-panel" aria-label={t("transcript.who")} tabIndex={0}>
            <h3>{t("transcript.who")}</h3>
            <ul>
              {who.map((lane) => {
                const speaker = speakers.get(lane.speaker)!;
                return (
                  <li key={lane.speaker} className={`rt-tone-${speaker.tone}`}>
                    <span className="rt-name" title={speaker.name}>
                      {speaker.name}
                    </span>
                    <span className="rt-strip" aria-hidden="true">
                      {lane.parts.map((part) => (
                        <i key={part.left} style={{ left: `${part.left}%`, width: `${part.width}%` }} />
                      ))}
                    </span>
                    <span className="rt-share">{lane.share}%</span>
                  </li>
                );
              })}
            </ul>
          </aside>
        ) : null}
        <div
          ref={scroller}
          className="rt-text"
          data-testid="result-text"
          role="region"
          aria-label={t("result.label")}
          // Focused after the search, the arrows and Page keys move through it.
          tabIndex={0}
        >
          {Array.from({ length: chunks }, (_, chunk) => {
            const own = all.slice(chunk * CHUNK, (chunk + 1) * CHUNK);
            const drawn = near.has(chunk) || wanted.includes(chunk);
            return (
              <div
                key={own[0].id}
                data-chunk={chunk}
                style={drawn ? undefined : { height: heights.current.get(chunk) ?? guess(own) }}
              >
                {drawn
                  ? own.map((block, i) => {
                      const index = chunk * CHUNK + i;
                      const speaker = speakers.get(block.paragraph.speakerId ?? -1);
                      return (
                        <Paragraph
                          key={block.id}
                          block={block}
                          speaker={speaker?.name}
                          tone={speaker?.tone ?? 0}
                          found={byBlock.get(index)}
                          current={current?.block === index ? current : undefined}
                          at={index === jumped}
                        />
                      );
                    })
                  : null}
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}
