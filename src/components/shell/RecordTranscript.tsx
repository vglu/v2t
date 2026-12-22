/**
 * The text of a stored record (card 146): paragraphs with times and speakers,
 * only the part near the view on the page and its own search. Beside it the
 * left column: the video and who spoke when. The player (card 151) marks the
 * phrase heard, follows it, and plays what is pressed. A press listens; "Edit"
 * or F2 types into a paragraph (card 154).
 */
import {
  Fragment,
  type KeyboardEvent,
  memo,
  type MouseEvent,
  type ReactNode,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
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
import { editorFor, leaveEditor, type SpeakerOp } from "../../lib/record/edits";
import { historyKey } from "../../lib/record/historyKey";
import { createPlayer, type Player } from "../../lib/record/player";
import { frameSeconds, framesByParagraph, type KeyFrame } from "../../lib/record/frames";
import type { RecordDoc } from "../../lib/record/record";
import type { ComponentsStore } from "../../lib/useComponents";
import { EditField } from "./EditField";
import { FindReplacePanel } from "./FindReplacePanel";
import { ActionMenu } from "./ActionMenu";
import { FrameStrip, KeyFramesBusy, KeyFramesItem, KeyFramesNote, useKeyFrames } from "./KeyFrames";
import { VersionsPanel } from "./VersionsPanel";
import { startSession } from "../../lib/record/versions";
import { PlayerControls, usePlayerKeys } from "./Player";
import type { Jump } from "./ResultText";
import { assign, type Clip, clipsOf, speakerForKey, speechOf } from "../../lib/record/speakerEdit";
import { SpeakerList } from "./SpeakerList";
import { SpeakerMenu } from "./SpeakerMenu";
import { SpeakersPanel } from "./SpeakersPanel";
import "./RecordTranscript.css";

/** Paragraphs that come to the page or leave it together. */
const CHUNK = 20;
/** From this width the column stands beside the text (as in the stylesheet). */
const WIDE = 640;
/** A press on the text waits this long for a second one that selects a word. */
const PRESS_MS = 300;
const SCROLL_KEYS = new Set(["PageUp", "PageDown", "Home", "End", "ArrowUp", "ArrowDown"]);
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

/** What the player may play, as the window addresses it. */
export type Media = {
  src: string;
  kind: "audio" | "video";
  /** The store's own copy, which "Delete audio" removes. */
  copy: boolean;
  /** Which of the record's files it is, as Rust named it. */
  from?: string;
  /** Where the sound starts on the file's clock. */
  soundStartMs?: number;
};

type ParagraphProps = {
  player: Player;
  /** Its times can be pressed to play. */
  playable: boolean;
  block: Block;
  speaker: string | undefined;
  /** 0..3, the colour of the speaker. */
  tone: number;
  found: Match[] | undefined;
  current: Match | undefined;
  /** The time of the summary that points here. */
  at: boolean;
  /** Types into this paragraph; `undefined`: there is nothing to type into. */
  onEdit: ((block: number) => void) | undefined;
  /** The field that stands instead of the speech. */
  field: ReactNode;
  /** Its change was the last one stored. */
  saved: boolean;
  /** Card 157: selected with Ctrl or Shift and a press. */
  selected: boolean;
  /** "Change speaker"; `undefined`: nothing to change. */
  onSpeaker: ((block: number) => void) | undefined;
  /** The menu of "Change speaker", when it is open on this paragraph. */
  menu: ReactNode;
  /** Card 166: the key frames of the video that belong to this paragraph. */
  frames: KeyFrame[] | undefined;
  soundStartMs: number;
  onFrame: (frame: KeyFrame) => void;
};

const Paragraph = memo(function Paragraph(props: ParagraphProps) {
  const { player, playable, block, speaker, tone, found, current, at } = props;
  const { onEdit, field, saved, selected, onSpeaker, menu } = props;
  const { frames, soundStartMs, onFrame } = props;
  const { t } = useTranslation("shell");
  // Only the paragraph that holds the phrase heard, or held it, redraws.
  const now = useSyncExternalStore(player.subscribe, () => {
    const id = player.phrase();
    return block.spans.some(({ phrase }) => phrase.id === id) ? id : null;
  });
  // The field holds the speech; a span that was not recognised stays as it is.
  const shown = field
    ? block.spans.filter(({ phrase }) => phrase.kind !== "speech")
    : block.spans;
  // A run of speech is one paragraph of text; a lost span has a line of its own.
  const runs: Block["spans"][] = [];
  for (const span of shown) {
    const run = runs[runs.length - 1];
    if (run && span.phrase.kind === "speech" && run[0].phrase.kind === "speech") run.push(span);
    else runs.push([span]);
  }
  const start = block.paragraph.startMs;
  return (
    <div
      className={["rt-para", at && "rt-at", now !== null && "rt-live", selected && "rt-selected"]
        .filter(Boolean)
        .join(" ")}
      tabIndex={0}
      data-block={block.id}
      data-selected={selected || undefined}
    >
      <div className="rt-who">
        {start === null ? null : playable ? (
          <button
            type="button"
            className="rt-time"
            aria-label={t("player.play_from", { time: clock(start) })}
          >
            [{clock(start)}]
          </button>
        ) : (
          <span className="rt-time">[{clock(start)}]</span>
        )}
        {speaker ? <strong className={`rt-tone-${tone}`}>{speaker}</strong> : null}
        {saved ? (
          <span className="rt-saved">
            <span aria-hidden="true">✓ </span>
            {t("edit.saved")}
          </span>
        ) : null}
        {selected ? <span className="sr-only">{t("speaker_edit.selected")}</span> : null}
        {onSpeaker && !field ? (
          <button
            type="button"
            className="rt-edit rt-speaker-change"
            aria-label={
              start === null
                ? t("speaker_edit.change")
                : t("speaker_edit.change_at", { time: clock(start) })
            }
            aria-expanded={menu ? true : false}
            onClick={() => onSpeaker(block.id)}
          >
            {t("speaker_edit.change")}
          </button>
        ) : null}
        {onEdit && !field ? (
          <button
            type="button"
            className="rt-edit"
            title={t("edit.edit_hint")}
            aria-label={
              start === null ? t("edit.edit") : t("edit.edit_at", { time: clock(start) })
            }
            onClick={() => onEdit(block.id)}
          >
            {t("edit.edit")}
          </button>
        ) : null}
      </div>
      {menu}
      {field}
      {/* A text without times is a paragraph of the file: its lines are kept. */}
      {start === null
        ? shown.flatMap(({ phrase, from }) =>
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
              title={playable && run[0].phrase.kind !== "lost" ? t("player.click_hint") : undefined}
            >
              {run.map(({ phrase, from }, i) => (
                <Fragment key={phrase.id}>
                  {i > 0 ? marked(" ", from - 1, found ?? [], current) : null}
                  <span data-phrase={phrase.id} className={phrase.id === now ? "rt-now" : undefined}>
                    {found ? marked(phrase.text, from, found, current) : phrase.text}
                  </span>
                </Fragment>
              ))}
            </p>
          ))}
      {frames ? (
        <FrameStrip
          frames={frames}
          soundStartMs={soundStartMs}
          onFrame={onFrame}
          disabled={!playable}
        />
      ) : null}
    </div>
  );
});

/** Between the bars: the scroll margins say how much they cover. */
function freeView(element: HTMLElement) {
  const area = scrollerOf(element)?.getBoundingClientRect();
  const style = getComputedStyle(element);
  return {
    top: (area?.top ?? 0) + (parseFloat(style.scrollMarginTop) || 0),
    bottom: (area?.bottom ?? window.innerHeight) - (parseFloat(style.scrollMarginBottom) || 0),
  };
}

/** Seen whole, under no bar. */
function inFreeView(element: HTMLElement) {
  const own = element.getBoundingClientRect();
  if (!own.height) return false;
  const free = freeView(element);
  return own.top >= free.top && own.bottom <= free.bottom;
}

/** A piece of the text and where it stood on the screen. */
type Place = { element: HTMLElement; top: number };

/** The first line read under the bars: a phrase, else a paragraph without times. */
function readingPlace(text: HTMLElement): Place | undefined {
  let above: Place | undefined;
  for (const element of text.querySelectorAll<HTMLElement>(".rt-para p, [data-phrase]")) {
    const own = element.getBoundingClientRect();
    if (!own.height) continue;
    // Within a pixel: a place brought to the edge is not above it.
    if (own.top >= freeView(element).top - 1) return { element, top: own.top };
    above = { element, top: own.top };
  }
  // One piece longer than the view.
  return above;
}

/** Scrolls so that the piece stands where it stood, never under a bar. */
function putBack({ element, top }: Place) {
  const own = element.getBoundingClientRect().top;
  const by = own - (top < 0 ? top : Math.max(top, freeView(element).top));
  if (Math.abs(by) < 1) return;
  const area = scrollerOf(element);
  if (area) area.scrollTop += by;
  else window.scrollBy?.(0, by);
}

/** What scrolls the text: the nearest ancestor that does, else the window. */
function scrollerOf(element: HTMLElement | null) {
  for (let at = element?.parentElement; at; at = at.parentElement) {
    if (/auto|scroll/.test(getComputedStyle(at).overflowY)) return at;
  }
  return null;
}

type Props = {
  doc: RecordDoc;
  /** Told the record as it is after a change of its text. */
  onChange?: (doc: RecordDoc) => void;
  jump?: Jump;
  /** The bar the search goes into; `null` until it is on the page. Without the
   * prop the search stands above the text. */
  toolsSlot?: HTMLElement | null;
  /** Nothing to play: the screen is the text alone. */
  media?: Media | null;
  /** The bar at the foot of the screen for the player; as `toolsSlot`. */
  playerSlot?: HTMLElement | null;
  onMediaError?: () => void;
  /** For the download of what tells speakers apart. */
  components?: ComponentsStore;
};

export function RecordTranscript(props: Props) {
  const { jump, toolsSlot, media, playerSlot, onMediaError, onChange } = props;
  const { t } = useTranslation("shell");
  const [editor] = useState(() => editorFor(props.doc));
  const edit = useSyncExternalStore(editor.subscribe, editor.snapshot);
  const { doc, session } = edit;
  useEffect(() => editor.adopt(props.doc), [editor, props.doc]);
  useEffect(() => () => leaveEditor(editor), [editor]);
  const changed = useRef(props.doc);
  useEffect(() => {
    if (doc === changed.current) return;
    changed.current = doc;
    if (doc !== props.doc) onChange?.(doc);
  }, [doc, props.doc, onChange]);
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
  const editing = session ? all.findIndex((block) => block.id === session.block) : -1;
  // Card 157: paragraphs picked with Ctrl or Shift and a press, and the one whose
  // "Change speaker" is open. Both are of the paragraph's first phrase.
  const [selected, setSelected] = useState<ReadonlySet<number>>(() => new Set());
  const [menu, setMenu] = useState<number | null>(null);
  // Card 155: the panel "Find and replace".
  const [replacing, setReplacing] = useState(false);
  // Card 159: the panel "Versions".
  const [versioning, setVersioning] = useState(false);
  const anchor = useRef<number>(undefined);

  const [player] = useState(() => createPlayer(doc.phrases));
  useLayoutEffect(() => player.setPhrases(doc.phrases), [player, doc.phrases]);
  const timed = useMemo(() => doc.phrases.some((phrase) => phrase.startMs !== null), [doc]);
  const playable = Boolean(media) && timed;
  usePlayerKeys(player, Boolean(media));
  const soundStart = (media?.soundStartMs ?? 0) / 1000;
  const soundLength = (doc.durationMs ?? 0) / 1000;
  useLayoutEffect(
    () => player.setSoundStart(soundStart, soundLength),
    [player, soundStart, soundLength],
  );
  // Card 166: key frames stand at the paragraph their time falls in.
  const keyFrames = useKeyFrames(props.doc.id);
  const frameMap = useMemo(
    () =>
      keyFrames.shown
        ? framesByParagraph(
            all.map((block) => block.paragraph),
            keyFrames.frames,
            media?.soundStartMs ?? 0,
          )
        : new Map<number, KeyFrame[]>(),
    [all, keyFrames.shown, keyFrames.frames, media?.soundStartMs],
  );
  const onFrame = useCallback(
    (frame: KeyFrame) => {
      setFollow(true);
      player.seek(frameSeconds(frame, soundStart * 1000));
    },
    [player, soundStart],
  );
  const blockOf = useMemo(
    () => new Map(all.flatMap((block, i) => block.spans.map(({ phrase }) => [phrase.id, i] as const))),
    [all],
  );
  // Following the sound: the phrase heard is kept in view.
  const [follow, setFollow] = useState(true);
  const following = useRef(true);
  following.current = follow;
  const [spot, setSpot] = useState<{ block: number; phrase: number; turn: number }>();
  const heard = useRef<{ block: number; phrase: number }>(undefined);
  const skip = useRef<number>(undefined);
  useEffect(
    () =>
      player.subscribe(() => {
        const id = player.phrase();
        const block = id === null ? undefined : blockOf.get(id);
        if (id === null || block === undefined || id === heard.current?.phrase) return;
        heard.current = { block, phrase: id };
        // What was pressed is in view already.
        if (id === skip.current) skip.current = undefined;
        else if (following.current) {
          setSpot((before) => ({ block, phrase: id, turn: before?.turn ?? 0 }));
        }
      }),
    [player, blockOf],
  );
  // Before anything was played there is no place to go back to.
  const hearing = useSyncExternalStore(player.subscribe, () => player.phrase() !== null);
  // A video without a picture, or one hidden by its own button.
  const [sightless, setSightless] = useState<string>();
  const [videoOff, setVideoOff] = useState(false);
  const video = media?.kind === "video" && sightless !== media.src;

  const [hidden, setHidden] = useState(panelHidden);
  const root = useRef<HTMLDivElement>(null);
  const [wide, setWide] = useState(false);
  useEffect(() => {
    const own = root.current;
    if (!own || typeof ResizeObserver === "undefined") return;
    const area = scrollerOf(own);
    const observer = new ResizeObserver(() => {
      setWide(own.clientWidth >= WIDE);
      own.style.setProperty("--rt-view", `${area?.clientHeight ?? window.innerHeight}px`);
    });
    observer.observe(own);
    if (area) observer.observe(area);
    return () => observer.disconnect();
  }, []);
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
  const wanted = [
    current?.block,
    jumped >= 0 ? jumped : undefined,
    spot?.block,
    editing >= 0 ? editing : undefined,
  ].flatMap((block) => (block === undefined ? [] : [Math.floor(block / CHUNK)]));
  useLayoutEffect(() => {
    scroller.current?.querySelector("mark.cur")?.scrollIntoView?.({ block: "center" });
  }, [matches, step]);
  useLayoutEffect(() => {
    const target = scroller.current?.querySelector<HTMLElement>(".rt-at");
    target?.focus({ preventScroll: true });
    target?.scrollIntoView?.({ block: "center" });
  }, [jumped, jump]);
  useLayoutEffect(() => {
    if (!spot) return;
    const phrase = scroller.current?.querySelector<HTMLElement>(`[data-phrase="${spot.phrase}"]`);
    if (phrase && !inFreeView(phrase)) phrase.scrollIntoView?.({ block: "center" });
  }, [spot]);
  // Another place was asked for: the sound does not take the view back.
  useEffect(() => {
    if (query.trim() || jump) setFollow(false);
  }, [query, step, jump]);

  // A scroll by hand ends the following.
  useEffect(() => {
    if (!playable) return;
    const own = (target: EventTarget | null) =>
      !(target instanceof Element && target.closest(".feed, input, select, textarea"));
    const onScroll = (event: Event) => {
      if (own(event.target) && !(event as WheelEvent).ctrlKey) setFollow(false);
    };
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (SCROLL_KEYS.has(event.code) && own(event.target)) setFollow(false);
    };
    // A press on the scrollbar itself.
    const onPress = (event: PointerEvent) => {
      const area = scrollerOf(root.current) ?? document.documentElement;
      if (event.target === area) setFollow(false);
    };
    const passive = { capture: true, passive: true };
    window.addEventListener("wheel", onScroll, passive);
    window.addEventListener("touchmove", onScroll, passive);
    window.addEventListener("pointerdown", onPress, passive);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("wheel", onScroll, passive);
      window.removeEventListener("touchmove", onScroll, passive);
      window.removeEventListener("pointerdown", onPress, passive);
      window.removeEventListener("keydown", onKey);
    };
  }, [playable]);

  /** A phrase of the list of matches is brought into view; the sound does not take the view back. */
  function showPhrase(phrase: number) {
    const block = blockOf.get(phrase);
    if (block === undefined) return;
    setFollow(false);
    setSpot((before) => ({ block, phrase, turn: (before?.turn ?? 0) + 1 }));
  }

  function backToCurrent() {
    setFollow(true);
    const at = heard.current;
    if (at) setSpot((before) => ({ ...at, turn: (before?.turn ?? 0) + 1 }));
    // The button leaves with the press: the keyboard stays with the text.
    scroller.current?.focus({ preventScroll: true });
  }

  // A press on the text plays from there; selecting words to copy does not.
  const waiting = useRef<number>(undefined);
  const undo = useRef<() => void>(undefined);
  const hadSelection = useRef(false);
  useEffect(() => () => window.clearTimeout(waiting.current), []);

  function playFrom(at: number, id: number, startMs: number) {
    setFollow(true);
    // What was pressed is in view already: the change it brings does not scroll.
    skip.current = id;
    const back = player.playPhrase(id, startMs);
    skip.current = undefined;
    heard.current = { block: at, phrase: id };
    return back;
  }

  const selectedAt = all.flatMap((block, i) => (selected.has(block.id) ? [i] : []));

  /** Ctrl toggles a paragraph, Shift takes everything from the last one picked. */
  function pick(id: number, range: boolean) {
    const at = all.findIndex((block) => block.id === id);
    const from = anchor.current === undefined ? -1 : all.findIndex((b) => b.id === anchor.current);
    setSelected((before) => {
      const next = new Set(range && from >= 0 ? [] : before);
      if (range && from >= 0) {
        for (let i = Math.min(from, at); i <= Math.max(from, at); i += 1) next.add(all[i].id);
      } else if (!next.delete(id)) next.add(id);
      return next;
    });
    if (!range || from < 0) anchor.current = id;
  }

  function runSpeakerOp(op: SpeakerOp | null) {
    if (op) void editor.speakerOp(op);
  }

  /** The paragraphs, by their places in the text, are given to a speaker. */
  function give(to: { speakerId: number } | "new", paragraphs: number[]) {
    setMenu(null);
    setSelected(new Set());
    anchor.current = undefined;
    runSpeakerOp(assign(speechOf(doc, paragraphs), to));
  }

  function listen(speakerId: number) {
    const clips = clipsOf(doc, speakerId);
    if (!clips.length) return;
    setFollow(true);
    player.playClips(clips);
  }

  function listenClips(clips: Clip[]) {
    if (!clips.length) return;
    setFollow(true);
    player.playClips(clips);
  }

  function onTextMouseDown(event: MouseEvent) {
    // Shift and a press select the text itself; here they pick paragraphs.
    if ((event.shiftKey || event.ctrlKey || event.metaKey) && event.detail <= 1) {
      if (!(event.target as Element).closest("input, textarea, select, button")) event.preventDefault();
    }
    if (event.detail <= 1) hadSelection.current = Boolean(window.getSelection()?.toString());
  }

  // Typing: the view stays with the field, the sound waits.
  const startEdit = useCallback(
    (id: number) => {
      window.clearTimeout(waiting.current);
      const block = all.find((own) => own.id === id);
      if (!block) return;
      if (player.playing()) player.toggle();
      setFollow(false);
      // Card 159: the text as it is, kept once per session before it is changed.
      void startSession(editor.snapshot().doc.id);
      void editor.open(id, block.paragraph.phraseIds);
    },
    [all, player, editor],
  );
  // The keyboard goes back to the paragraph; the view is where it was.
  function doneEditing(id: number) {
    scroller.current
      ?.querySelector<HTMLElement>(`[data-block="${id}"]`)
      ?.focus({ preventScroll: true });
  }

  function onParagraphKey(event: KeyboardEvent<HTMLDivElement>) {
    const own = event.target as HTMLElement;
    if (!own.dataset.block || event.ctrlKey || event.altKey || event.metaKey) return;
    const block = all.find((b) => b.id === Number(own.dataset.block));
    if (!block) return;
    const speaker = speakerForKey(doc, event.key);
    if (event.key === "Escape" && (selected.size || menu !== null)) {
      event.preventDefault();
      setSelected(new Set());
      setMenu(null);
    } else if (speaker !== undefined && !event.shiftKey) {
      // The keys 1 to 9 give the selected paragraphs, else this one, to that speaker.
      event.preventDefault();
      const at = all.findIndex((b) => b.id === block.id);
      give({ speakerId: speaker }, selectedAt.length ? selectedAt : [at]);
    } else if (event.key === "F2" && block.spans.some(({ phrase }) => phrase.kind === "speech")) {
      event.preventDefault();
      startEdit(block.id);
    } else if (event.key === "Enter" && playable) {
      const { id, startMs } = block.spans[0].phrase;
      if (startMs === null) return;
      event.preventDefault();
      playFrom(blockOf.get(id)!, id, startMs);
    }
  }

  // Ctrl+Z and Ctrl+Y outside a field; a field keeps its own.
  useEffect(() => {
    function onKey(event: globalThis.KeyboardEvent) {
      const walk = historyKey(event);
      if (event.defaultPrevented || !walk) return;
      const target = event.target instanceof Element ? event.target : document.body;
      if (target.closest("input, textarea, select, [contenteditable='true']")) return;
      if (document.querySelector('[data-view="settings"], [data-view="components"], [aria-modal="true"]')) return;
      // A text that is out of sight (another tab) is not changed by a key.
      if (root.current?.closest("[hidden]")) return;
      const again = walk === "redo";
      const now = editor.snapshot().doc;
      if (!(again ? now.canRedo : now.canUndo)) return;
      event.preventDefault();
      void (again ? editor.redo() : editor.undo());
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [editor]);

  function onTextClick(event: MouseEvent<HTMLDivElement>) {
    // The field and the buttons of editing are not the text to listen to.
    if ((event.target as Element).closest(".rt-editor, .rt-edit, .rt-speaker-menu, .rt-frames")) return;
    if (event.shiftKey || event.ctrlKey || event.metaKey) {
      const own = (event.target as Element).closest<HTMLElement>("[data-block]");
      if (own && !(event.target as Element).closest("button, input, select, textarea")) {
        pick(Number(own.dataset.block), event.shiftKey);
      }
      return;
    }
    if (!playable) return;
    window.clearTimeout(waiting.current);
    // The second press of a double click selects a word; a first one that was
    // already played is taken back.
    if (event.detail > 1) {
      undo.current?.();
      undo.current = undefined;
      return;
    }
    undo.current = undefined;
    const cleared = hadSelection.current;
    hadSelection.current = false;
    if (cleared || window.getSelection()?.toString()) return;
    const target = event.target as Element;
    const para = target.closest<HTMLElement>("[data-block]");
    if (!para) return;
    const at = blockOf.get(Number(para.dataset.block));
    if (at === undefined) return;
    const { spans } = all[at];
    const pressed = target.closest<HTMLElement>("[data-phrase]");
    const { phrase } =
      spans.find((span) => span.phrase.id === Number(pressed?.dataset.phrase)) ?? spans[0];
    const { id, startMs } = phrase;
    if (startMs === null) return;
    // A time is a button: there is no word to select.
    if (target.closest("button")) {
      playFrom(at, id, startMs);
      return;
    }
    waiting.current = window.setTimeout(() => {
      if (!window.getSelection()?.toString()) undo.current = playFrom(at, id, startMs);
    }, PRESS_MS);
  }

  // Ctrl+F searches this text: the browser's own search sees only a part of it.
  useEffect(() => {
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (!(event.ctrlKey || event.metaKey) || event.altKey || event.code !== "KeyF") return;
      // Under the settings screen this one is not to be seen.
      if (input.current?.closest('[data-view="settings"], [data-view="components"]')) return;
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

  // Hiding or showing the column or the video reflows the text: what is read
  // stays where it is, and what is played stays in view while it is followed.
  const held = useRef<Place>(undefined);
  const last = useRef<Place>(undefined);
  const playingElement = () =>
    following.current && heard.current
      ? scroller.current?.querySelector<HTMLElement>(`[data-phrase="${heard.current.phrase}"]`)
      : null;
  function holdPlace() {
    const playing = playingElement();
    if (playing && inFreeView(playing)) {
      held.current = { element: playing, top: playing.getBoundingClientRect().top };
      return;
    }
    // Nothing was scrolled since the last time: the same piece, though more
    // text above it may have come into view.
    const before = last.current;
    held.current =
      before?.element.isConnected &&
      Math.abs(before.element.getBoundingClientRect().top - before.top) < 2
        ? before
        : scroller.current
          ? readingPlace(scroller.current)
          : undefined;
  }
  useLayoutEffect(() => {
    const place = held.current;
    if (!place) return;
    held.current = undefined;
    // The bars are measured again after the layout: put back once more then.
    let frames = 2;
    let frame = 0;
    const put = () => {
      putBack(place);
      const playing = playingElement();
      if (playing && !inFreeView(playing)) playing.scrollIntoView?.({ block: "center" });
      last.current = { element: place.element, top: place.element.getBoundingClientRect().top };
      if (frames-- > 0) frame = requestAnimationFrame(put);
    };
    put();
    return () => cancelAnimationFrame(frame);
  }, [hidden, videoOff]);

  function togglePanel() {
    holdPlace();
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
  // Speakers are told apart on the times of the sound (card 156).
  const offer = doc.hasTimes;
  const column = (panel || offer || video) && !hidden;
  // Only a picture that is shown covers the text above which it stands.
  const picture = video && column && !videoOff;
  // Under the video where there is room beside the text, else at the foot.
  const controls = media ? <PlayerControls player={player} durationMs={doc.durationMs} /> : null;
  const controlsInColumn = column && video && wide;
  const foot = media ? (
    <>
      {playable && !follow && hearing ? (
        <button type="button" className="rt-back" onClick={backToCurrent}>
          <span aria-hidden="true">↓ </span>
          {t("player.back_current")}
        </button>
      ) : null}
      {controlsInColumn ? null : controls}
    </>
  ) : null;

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
      {doc.canUndo || doc.canRedo ? (
        <>
          {/* Signs, as the player's buttons: the bar must stay low at 800×600. */}
          <button
            type="button"
            className="rt-history"
            title={t("edit.undo_keys")}
            aria-label={t("edit.undo")}
            disabled={!doc.canUndo}
            onClick={() => void editor.undo()}
          >
            <span aria-hidden="true">↶ {t("edit.undo")}</span>
          </button>
          <button
            type="button"
            className="rt-history"
            title={t("edit.redo_keys")}
            aria-label={t("edit.redo")}
            disabled={!doc.canRedo}
            onClick={() => void editor.redo()}
          >
            <span aria-hidden="true">↷ {t("edit.redo")}</span>
          </button>
        </>
      ) : null}
      {doc.paragraphs.some((p) => p.phraseIds.length > 0) ? (
        <button
          type="button"
          aria-expanded={replacing}
          aria-controls="rt-replace"
          onClick={() => {
            if (!replacing) void startSession(doc.id);
            setReplacing(!replacing);
          }}
        >
          {t("replace.open")}
        </button>
      ) : null}
      {doc.paragraphs.some((p) => p.phraseIds.length > 0) ? (
        <button
          type="button"
          aria-expanded={versioning}
          aria-controls="rt-versions"
          onClick={() => setVersioning(!versioning)}
        >
          {t("versions.open")}
        </button>
      ) : null}
      <KeyFramesBusy frames={keyFrames} />
      {/* What is seldom needed: out of the row, one press away (card 210). */}
      {(keyFrames.hasVideo && !keyFrames.busy) || panel || offer || video ? (
        <ActionMenu
          id="rt-more-list"
          className="rt-more"
          ariaLabel={t("result.more_actions")}
          listLabel={t("result.more_actions")}
          label={<span aria-hidden="true">⋯</span>}
        >
          {(close) => (
            <>
              <KeyFramesItem frames={keyFrames} onPress={close} />
              {panel || offer || video ? (
                <button
                  type="button"
                  aria-expanded={!hidden}
                  aria-controls="rt-panel"
                  title={t(hidden ? "transcript.panel_show_hint" : "transcript.panel_hide_hint")}
                  onClick={() => {
                    close();
                    togglePanel();
                  }}
                >
                  {t(hidden ? "transcript.panel_show" : "transcript.panel_hide")}
                </button>
              ) : null}
            </>
          )}
        </ActionMenu>
      ) : null}
    </div>
  );

  return (
    <div
      ref={root}
      className={["rt", video && "rt--video", picture && "rt--picture"].filter(Boolean).join(" ")}
    >
      {toolsSlot === undefined ? tools : toolsSlot && createPortal(tools, toolsSlot)}
      <KeyFramesNote frames={keyFrames} />
      {jump && jumped < 0 ? (
        <p className="record-note record-partial" role="status">
          {t("result.place_not_found")}
        </p>
      ) : null}
      <p className="sr-only" role="status">
        {edit.saved === null ? "" : t("edit.saved")}
      </p>
      {edit.failed && !session ? (
        <p className="record-note record-partial" role="alert">
          {t("edit.failed_change")}
        </p>
      ) : null}
      {replacing ? (
        <div id="rt-replace">
          <FindReplacePanel
            doc={doc}
            editor={editor}
            onShow={showPhrase}
            onClose={() => setReplacing(false)}
          />
        </div>
      ) : null}
      {versioning ? (
        <div id="rt-versions">
          <VersionsPanel
            doc={doc}
            editor={editor}
            onShow={showPhrase}
            onPlay={
              playable
                ? (phrase, startMs) => {
                    const at = blockOf.get(phrase);
                    if (at !== undefined) playFrom(at, phrase, startMs);
                  }
                : undefined
            }
            onClose={() => setVersioning(false)}
          />
        </div>
      ) : null}
      <div className="rt-body">
        {/* Hidden, not removed: the sound goes on. */}
        <div className="rt-column" id="rt-panel" hidden={!column}>
          {media ? (
            <div className="rt-media">
              {media.kind === "audio" ? (
                <audio
                  key={media.src}
                  ref={player.attach}
                  data-testid="record-media"
                  src={media.src}
                  preload="metadata"
                  onError={onMediaError}
                />
              ) : (
                <>
                  <video
                    key={media.src}
                    ref={player.attach}
                    className="rt-video"
                    data-testid="record-media"
                    src={media.src}
                    preload="metadata"
                    playsInline
                    hidden={!video || videoOff}
                    onClick={player.toggle}
                    onError={onMediaError}
                    onLoadedMetadata={(event) => {
                      if (!event.currentTarget.videoWidth) setSightless(media.src);
                    }}
                  />
                  {video ? (
                    <button
                      type="button"
                      className="rt-video-toggle"
                      title={t(videoOff ? "player.show_video_hint" : "player.hide_video_hint")}
                      onClick={() => {
                        holdPlace();
                        setVideoOff(!videoOff);
                      }}
                    >
                      {t(videoOff ? "player.show_video" : "player.hide_video")}
                    </button>
                  ) : null}
                </>
              )}
            </div>
          ) : null}
          {controlsInColumn ? controls : null}
          {panel ? (
          <aside className="rt-side" aria-label={t("transcript.who")} tabIndex={0}>
            <h3>{t("transcript.who")}</h3>
            <SpeakerList
              doc={doc}
              lanes={who}
              speakers={speakers}
              onListen={playable ? listen : undefined}
              canListen={(id) => clipsOf(doc, id).length > 0}
              onOp={runSpeakerOp}
              settle={() => editor.settled()}
              onListenClips={playable ? listenClips : undefined}
            />
          </aside>
          ) : null}
          {offer ? <SpeakersPanel doc={doc} components={props.components} /> : null}
        </div>
        <div
          ref={scroller}
          className={playable ? "rt-text rt-text--playable" : "rt-text"}
          onClick={onTextClick}
          onKeyDown={onParagraphKey}
          onMouseDown={onTextMouseDown}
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
                          player={player}
                          playable={playable}
                          block={block}
                          speaker={speaker?.name}
                          tone={speaker?.tone ?? 0}
                          found={byBlock.get(index)}
                          current={current?.block === index ? current : undefined}
                          at={index === jumped}
                          onEdit={
                            block.spans.some(({ phrase }) => phrase.kind === "speech")
                              ? startEdit
                              : undefined
                          }
                          field={
                            index === editing ? (
                              <EditField editor={editor} onDone={() => doneEditing(block.id)} />
                            ) : null
                          }
                          saved={block.id === edit.saved}
                          selected={selected.has(block.id)}
                          onSpeaker={
                            block.spans.some(({ phrase }) => phrase.kind === "speech")
                              ? (id) => setMenu((now) => (now === id ? null : id))
                              : undefined
                          }
                          frames={frameMap.get(index)}
                          soundStartMs={media?.soundStartMs ?? 0}
                          onFrame={onFrame}
                          menu={
                            menu === block.id ? (
                              <SpeakerMenu
                                doc={doc}
                                index={index}
                                selected={selectedAt}
                                names={speakers}
                                onGive={give}
                                onClose={() => setMenu(null)}
                              />
                            ) : null
                          }
                        />
                      );
                    })
                  : null}
              </div>
            );
          })}
        </div>
      </div>
      {playerSlot === undefined ? (
        <div className="rt-foot">{foot}</div>
      ) : (
        playerSlot && createPortal(foot, playerSlot)
      )}
    </div>
  );
}
