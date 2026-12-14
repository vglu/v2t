/** The finished text itself and what to do with it (card 98). */
import { type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  isImageOrDocument,
  sendLines,
  serviceLabel,
  type ServiceLabel,
} from "../../lib/addInput";
import { paragraphAt } from "../../lib/briefResult";
import { LazyBoundary, RecordTranscript } from "../../lazyScreens";
import type { Media } from "./RecordTranscript";
import {
  deleteRecordAudio,
  fileSize,
  findRecord,
  type FoundRecord,
  openRecordMedia,
  recordClipboardText,
  type RecordDoc,
} from "../../lib/record/record";
import { briefServiceReady } from "../../lib/briefService";
import { isNoSpeech } from "../../lib/errorCatalog";
import {
  isOneOfMany,
  languageMismatch,
  nameAndFolder,
  originOf,
  paragraphs,
  readRecordText,
  type TextProblem,
} from "../../lib/transcriptText";
import type { QueueItem } from "../../types/queue";
import type { AppSettings } from "../../types/settings";
import { plainPath } from "../../lib/plainPath";

/** Paragraphs added to the page at a time, so a long text does not hold it up. */
const BATCH = 60;
/** From about this length the end is out of sight, so it is named. */
const LONG = 2000;
/** How long the copy button says it has copied. */
const TICK_MS = 2000;
const STAMPS_KEY = "v2t.record.copyWithTimes";

function storedStamps() {
  try {
    return localStorage.getItem(STAMPS_KEY) === "1";
  } catch {
    return false;
  }
}

/** What the player of a record was given. */
type Opened = {
  of: string;
  /** `null`: nothing to play. */
  media: Media | null;
  /** There was a file, but the window could not play it. */
  broken?: boolean;
};

/** Asks Rust what the record may play. A picture that does not play gives way
 * to the sound alone (card 152 will make a copy that does). */
function useRecordMedia(recordId: string | undefined) {
  const [ask, setAsk] = useState({ of: recordId, turn: 0, soundOnly: false });
  const [opened, setOpened] = useState<Opened>();
  const soundOnly = ask.of === recordId && ask.soundOnly;
  const { turn } = ask;
  // Raised when the sound is let go: an answer asked before then is out of date.
  const epoch = useRef(0);
  useEffect(() => {
    if (!recordId) return;
    let current = true;
    const asked = epoch.current;
    const keep = (media: Media | null) => {
      if (current && asked === epoch.current) {
        setOpened({ of: recordId, media, broken: soundOnly && !media });
      }
    };
    void openRecordMedia(recordId, soundOnly)
      .then(async (found) => {
        if (!found) return keep(null);
        const { convertFileSrc } = await import("@tauri-apps/api/core");
        const src = convertFileSrc(found.path);
        keep({ src, kind: found.kind, copy: found.from === "copy" });
      })
      .catch(() => keep(null));
    return () => {
      current = false;
    };
  }, [recordId, soundOnly, turn]);

  const own = opened && opened.of === recordId ? opened : undefined;
  // Sound that failed has nothing to give way to.
  const picture = own?.media?.kind === "video";
  const failed = useCallback(() => {
    if (!recordId) return;
    if (soundOnly || !picture) setOpened({ of: recordId, media: null, broken: true });
    else setAsk((before) => ({ of: recordId, turn: before.turn + 1, soundOnly: true }));
  }, [recordId, soundOnly, picture]);
  // An original plays on: "Delete audio" removes only the store's copy.
  const original = own?.media?.copy === false;
  /** Before the sound is deleted: the element must not hold it. */
  const release = useCallback(() => {
    if (!recordId || original) return () => {};
    epoch.current += 1;
    setOpened({ of: recordId, media: null });
    return () => setAsk((before) => ({ of: recordId, turn: before.turn + 1, soundOnly: false }));
  }, [recordId, original]);
  return { media: own?.media ?? null, broken: Boolean(own?.broken), failed, release };
}

/** A time mark of the summary that was pressed; `seq` tells two presses apart. */
export type Jump = { time: string; timed: string; seq: number };

function Sheet({ text, jump }: { text: string; jump?: Jump }) {
  const { t } = useTranslation("shell");
  const all = useMemo(() => paragraphs(text), [text]);
  const at = useMemo(
    () => (jump ? paragraphAt(text, jump.timed, jump.time) : -1),
    [text, jump],
  );
  const [more, setCount] = useState(BATCH);
  // The paragraph asked for is on the page, however far down it is.
  const count = Math.max(more, at + 1);
  const marked = useRef<HTMLParagraphElement>(null);
  useEffect(() => {
    marked.current?.focus({ preventScroll: true });
    marked.current?.scrollIntoView?.({ block: "center" });
  }, [at, jump]);
  return (
    <>
      {jump && at < 0 ? (
        <p className="record-note record-partial" role="status">
          {t("result.place_not_found")}
        </p>
      ) : null}
      <section className="result-sheet" data-testid="result-text" aria-label={t("result.label")}>
        {all.slice(0, count).map((words, i) =>
          i === at ? (
            <p key={i} ref={marked} className="result-at" tabIndex={-1}>
              <span className="result-at-time">{jump!.time}</span>
              {words}
            </p>
          ) : (
            <p key={i}>{words}</p>
          ),
        )}
      </section>
      {count < all.length ? (
        <button type="button" className="result-more" onClick={() => setCount(count + BATCH)}>
          {t("result.more")}
        </button>
      ) : text.length > LONG ? (
        <p className="record-note result-end">{t("result.whole")}</p>
      ) : null}
    </>
  );
}

const written = ({ name, host }: ServiceLabel) => (host ? `${name} (${host})` : name);

/** "Audio saved · 52 MB · Delete audio" of a record that keeps its sound. */
function SavedAudio({
  recordId,
  bytes,
  onDelete,
}: {
  recordId: string;
  bytes: number;
  /** Lets go of the sound; returns how to take it up again. */
  onDelete: () => () => void;
}) {
  const { t, i18n } = useTranslation("shell");
  const [state, setState] = useState<"busy" | "deleted" | "failed">();
  const line = useRef<HTMLParagraphElement>(null);
  // The button is gone with the audio: the focus stays where it was.
  useEffect(() => {
    if (state === "deleted") line.current?.focus();
  }, [state]);
  function remove() {
    setState("busy");
    const again = onDelete();
    deleteRecordAudio(recordId)
      .then(
        () => setState("deleted"),
        () => setState("failed"),
      )
      .then(again);
  }
  return (
    <p className="record-note" data-testid="record-audio" role="status" tabIndex={-1} ref={line}>
      {state === "deleted" ? (
        t("result.audio_deleted")
      ) : (
        <>
          {t("result.audio_saved", { size: fileSize(bytes, i18n.language) })}
          {" · "}
          <button type="button" className="text-link" disabled={state === "busy"} onClick={remove}>
            {t("result.audio_delete")}
          </button>
          {state === "failed" ? ` ${t("result.audio_delete_failed")}` : null}
        </>
      )}
    </p>
  );
}

type Props = {
  item: QueueItem;
  path: string;
  settings: AppSettings;
  /** Copy is the one main action of a finished record. */
  main: boolean;
  /** "Make a summary", or the way to stop it. */
  summary: ReactNode;
  summaryRunning: boolean;
  redoDisabled: boolean;
  onRedo: () => void;
  onOpenFile: (path: string) => void;
  onReveal: (path: string) => void;
  /** Opens the choice of who recognises the speech. */
  onSwitchLocal?: () => void;
  /** Shows and marks the paragraph said at a time. */
  jump?: Jump;
  /** Told when the file read has no words in it. */
  onNoSpeech?: () => void;
  /** Told the stored record of this text. */
  onRecord?: (doc: RecordDoc) => void;
};

export function ResultText({
  item,
  path,
  settings,
  main,
  summary,
  summaryRunning,
  redoDisabled,
  onRedo,
  onOpenFile,
  onReveal,
  onSwitchLocal,
  jump,
  onNoSpeech,
  onRecord,
}: Props) {
  const { t } = useTranslation("shell");
  const { t: tQueue } = useTranslation("queue");
  const [read, setRead] = useState<{ text?: string; problem?: TextProblem }>({});
  const [copied, setCopied] = useState<"copied" | "copy_failed" | null>(null);
  const asked = useRef(0);
  // Not known yet: undefined.
  const [found, setFound] = useState<FoundRecord>();
  const [stamps, setStamps] = useState(storedStamps);
  // The record as text, made before it is asked for. `text: null`: it was not made.
  const [made, setMade] = useState<{ of: string; text: string | null }>();
  const [again, setAgain] = useState(0);
  const [findSlot, setFindSlot] = useState<HTMLDivElement | null>(null);
  const [playerSlot, setPlayerSlot] = useState<HTMLDivElement | null>(null);
  const [bar, setBar] = useState<HTMLDivElement | null>(null);

  const load = useCallback(() => {
    const ask = ++asked.current;
    void readRecordText(item.id, path).then((answer) => {
      if (ask === asked.current) setRead(answer);
    });
  }, [item.id, path]);

  // Read again on return to the window: the file may have been edited or moved.
  useEffect(() => {
    load();
    window.addEventListener("focus", load);
    return () => {
      asked.current += 1;
      window.removeEventListener("focus", load);
    };
  }, [load]);

  useEffect(() => {
    let current = true;
    // The record of another file is not this one's, not even for a moment.
    setFound(undefined);
    void findRecord(item.id, path).then((answer) => {
      if (current) setFound(answer);
    });
    return () => {
      current = false;
    };
  }, [item.id, path]);

  useEffect(() => {
    if (copied !== "copied") return;
    const timer = window.setTimeout(() => setCopied(null), TICK_MS);
    return () => window.clearTimeout(timer);
  }, [copied]);

  const { text, problem } = read;
  // The file of a playlist is one video of it: its silence says nothing of the rest.
  const silent = text !== undefined && isNoSpeech(text) && !isOneOfMany(item);
  useEffect(() => {
    if (silent) onNoSpeech?.();
  }, [silent, onNoSpeech]);
  const missing = problem === "missing";
  // A playlist row is its last video: without that file, no record is surely it.
  const record = missing && isOneOfMany(item) ? undefined : (found?.doc ?? undefined);
  const gone = missing && !record && found !== undefined;
  const sound = useRecordMedia(record?.id);
  useEffect(() => {
    if (record) onRecord?.(record);
  }, [record, onRecord]);

  // Read ahead: the clipboard is only open while the click is being handled.
  const speakerLabel = t("transcript.speaker", { n: "{n}" });
  const lostLabel = t("transcript.lost", { from: "{from}", to: "{to}" });
  const wantedCopy = record
    ? JSON.stringify([record.id, stamps, speakerLabel, lostLabel, again])
    : undefined;
  useEffect(() => {
    if (!record || !wantedCopy) return;
    let current = true;
    const keep = (made: string | null) => {
      if (current) setMade({ of: wantedCopy, text: made });
    };
    void recordClipboardText(record.id, stamps, speakerLabel, lostLabel).then(keep, () =>
      keep(null),
    );
    return () => {
      current = false;
    };
  }, [record, wantedCopy, stamps, speakerLabel, lostLabel]);
  // What the panel beside the text must stay under.
  useEffect(() => {
    if (!bar || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => {
      bar.parentElement?.style.setProperty("--result-bar", `${bar.offsetHeight}px`);
    });
    observer.observe(bar);
    return () => observer.disconnect();
  }, [bar]);
  const origin = originOf(item);
  const ticked = copied === "copied";
  const mismatch = useMemo(
    () => text !== undefined && languageMismatch(text, item.language),
    [text, item.language],
  );
  // What a redo would do with the settings as they are now.
  const cloudNow = sendLines(settings, [], false).some((line) => line.key === "audioGoes");
  const summaryTo = briefServiceReady(settings)
    ? sendLines(settings, [], true).find((line) => line.key === "summaryGoes")
    : undefined;

  function copy(words: string | null) {
    setCopied(null);
    if (words === null) {
      setCopied("copy_failed");
      // The next press may have it.
      setAgain(again + 1);
      return;
    }
    // Written at once, while the click still allows the clipboard.
    new Promise<void>((resolve) => resolve(navigator.clipboard.writeText(words))).then(
      () => setCopied("copied"),
      () => setCopied("copy_failed"),
    );
  }

  function chooseStamps(next: boolean) {
    setStamps(next);
    try {
      localStorage.setItem(STAMPS_KEY, next ? "1" : "0");
    } catch {
      // The choice then lasts until the screen is left.
    }
  }

  // With a record the text is here whatever became of the file; only a gone file matters.
  const shownProblem = record && !missing ? undefined : problem;
  const problemNote = shownProblem ? (
    <p className="record-note record-partial" data-testid="text-problem" role="alert">
      {t(`result.problem.${shownProblem}`)}
    </p>
  ) : null;

  const redo = (primary: boolean) => (
    <button
      type="button"
      className={primary ? "primary" : undefined}
      aria-describedby="result-redo-note"
      disabled={redoDisabled}
      onClick={onRedo}
    >
      {t("record.redo")}
    </button>
  );
  const redoNote = (
    <p className="record-note" id="result-redo-note">
      {t(cloudNow ? "result.redo_note_cloud" : "result.redo_note")}
    </p>
  );
  if (gone) {
    const { name, folder } = nameAndFolder(plainPath(path));
    return (
      <div className="result">
        {problemNote}
        <p className="record-note">{t("result.file", { name })}</p>
        <div className="record-actions result-actions">
          {redo(main)}
          <button type="button" onClick={() => onReveal(folder)}>
            {tQueue("actions.show_in_folder")}
          </button>
          <button type="button" className="text-link" onClick={load}>
            {t("result.check_again")}
          </button>
          {summaryRunning ? summary : null}
        </div>
        {redoNote}
      </div>
    );
  }

  // A record whose file is gone: the text is here, the file is made again.
  const fileGone = record !== undefined && missing;

  return (
    <div className="result">
      {/* Stays in view while the text is scrolled. */}
      {problem && !record ? null : (
        <div ref={setBar} className="record-actions result-actions result-bar" data-testid="result-bar">
          <button
            type="button"
            className={main ? "primary result-copy" : "result-copy"}
            disabled={record ? made?.of !== wantedCopy : found === undefined || text === undefined}
            onClick={() => {
              if (record) copy(made?.text ?? null);
              else if (text !== undefined) copy(text);
            }}
          >
            {ticked ? (
              <>
                <span aria-hidden="true">✓ </span>
                {t("result.copied")}
              </>
            ) : (
              t("result.copy")
            )}
          </button>
          {record?.hasTimes ? (
            <div className="result-times">
              <label className="result-stamps">
                <input
                  type="checkbox"
                  checked={stamps}
                  aria-describedby="result-stamps-hint"
                  onChange={(event) => chooseStamps(event.target.checked)}
                />
                <span>{t("transcript.copy_with_times")}</span>
              </label>
              <span className="result-stamps-hint" id="result-stamps-hint">
                {t(
                  record.speakers.length > 0
                    ? "transcript.times_hint_speakers"
                    : "transcript.times_hint",
                )}
              </span>
            </div>
          ) : null}
          {record ? <div className="result-bar-find" ref={setFindSlot} /> : null}
        </div>
      )}
      <div className="record-actions result-actions">
        {fileGone ? (
          <>
            {redo(false)}
            <button type="button" className="text-link" onClick={load}>
              {t("result.check_again")}
            </button>
          </>
        ) : (
          <>
            <button
              type="button"
              className={main && problem ? "primary" : undefined}
              onClick={() => onOpenFile(path)}
            >
              {tQueue("actions.open_file")}
            </button>
            <button type="button" onClick={() => onReveal(path)}>
              {tQueue("actions.show_in_folder")}
            </button>
          </>
        )}
      </div>
      {fileGone ? redoNote : null}
      {/* A success is seen on the button; this line only says it aloud. */}
      <p
        className={ticked || !copied ? "sr-only" : "result-copied"}
        data-testid="copy-status"
        role="status"
        aria-live="polite"
      >
        {copied ? t(`result.${copied}`) : ""}
      </p>
      {summary ? (
        <div className="result-summary">
          {summary}
          {summaryRunning ? null : (
            <p className="record-note" id="result-summary-note">
              {t("result.summary_note")}
              {summaryTo && "to" in summaryTo
                ? ` ${t(item.briefVideo ? "result.summary_sends_frames" : "result.summary_sends", {
                    to: written(summaryTo.to),
                  })}`
                : ""}
            </p>
          )}
        </div>
      ) : null}
      {problemNote}
      {origin ? (
        <p className="record-note result-origin" data-testid="text-origin">
          {origin === "cloud" && item.madeByHost
            ? t("result.origin.cloud_named", {
                service: written(serviceLabel(item.madeByHost)),
              })
            : t(`result.origin.${origin}`)}
          {origin === "cloud" && cloudNow && onSwitchLocal ? (
            <>
              {" "}
              <button type="button" className="text-link" onClick={onSwitchLocal}>
                {t("result.switch_local")}
              </button>
            </>
          ) : null}
        </p>
      ) : null}
      {mismatch ? (
        <p className="record-note record-partial" data-testid="text-language">
          {t("result.language_hint", {
            language: tQueue(`language.options.${item.language}`, {
              defaultValue: item.language ?? "",
            }),
          })}
        </p>
      ) : null}
      {isOneOfMany(item) ? (
        <p className="record-note" data-testid="text-one-of-many">
          {t("result.one_of_many")}
        </p>
      ) : null}
      {found?.unavailable ? (
        <p className="record-note record-partial" role="status">
          {t("errors.recordsUnavailable.what")} {t("errors.recordsUnavailable.hint")}
        </p>
      ) : null}
      {/* A picture or a document has nothing to hear: no times to promise. */}
      {record && !record.hasTimes && record.madeBy === "imported" && !isImageOrDocument(item.source) ? (
        <p className="record-note" data-testid="text-no-times">
          {t("result.no_times")}
        </p>
      ) : null}
      {record?.audioBytes != null ? (
        <SavedAudio
          key={record.id}
          recordId={record.id}
          bytes={record.audioBytes}
          onDelete={sound.release}
        />
      ) : null}
      {sound.broken ? (
        <p className="record-note record-partial" role="status">
          {t("player.cannot_play")}
        </p>
      ) : null}
      {record ? (
        <LazyBoundary>
          <RecordTranscript
            key={record.id}
            doc={record}
            jump={jump}
            toolsSlot={findSlot}
            media={sound.media}
            playerSlot={playerSlot}
            onMediaError={sound.failed}
          />
        </LazyBoundary>
      ) : found !== undefined && text !== undefined ? (
        <Sheet key={text} text={text} jump={jump} />
      ) : found !== undefined && problem ? null : (
        <p className="record-note">{t("result.loading")}</p>
      )}
      <p className="record-note">
        {t("record.saved_as")} <span className="record-path">{plainPath(path)}</span>
      </p>
      {/* Last, so that it stays at the foot of the view over the whole text. */}
      <div ref={setPlayerSlot} className="result-player" />
    </div>
  );
}
