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
import { CloudModelNotice } from "./CloudService";
import { ActionMenu } from "./ActionMenu";
import { type Exported, ExportMenu } from "./ExportMenu";
import { UpdateTextFile, updateTextFile } from "./UpdateTextFile";
import {
  cancelPlaybackCopy,
  deleteRecordAudio,
  editing,
  fileSize,
  findRecord,
  type FoundRecord,
  locateRecordMedia,
  makePlaybackCopy,
  openRecordMedia,
  readRecord,
  recordClipboardText,
  type RecordDoc,
  saveRecordAudioAgain,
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
import type { ComponentsStore } from "../../lib/useComponents";
import { plainPath } from "../../lib/plainPath";
import { isProbablyMac } from "../../lib/platform";

/** Paragraphs added to the page at a time, so a long text does not hold it up. */
const BATCH = 60;
/** From about this length the end is out of sight, so it is named. */
const LONG = 2000;
/** How long the copy button says it has copied. */
const TICK_MS = 2000;

/** What the player of a record was given. */
type Opened = {
  of: string;
  /** `null`: nothing to play. */
  media: Media | null;
  /** There was a file, but the window could not play it. */
  broken?: boolean;
  /** A copy that can be played is being made. */
  preparing?: boolean;
  /** The original was moved or changed. */
  moved?: boolean;
  /** The file has a picture that cannot be shown here: only its sound plays. */
  pictureLost?: boolean;
};

/** WKWebView on macOS does not open MKV: no need to wait for its error. */
function containerUnknown(path: string) {
  return (
    isProbablyMac() &&
    /\.mkv$/i.test(path) &&
    !document.createElement("video").canPlayType("video/x-matroska")
  );
}

/** Asks Rust what the record may play. What does not play gets a copy made
 * that does (card 152); failing that, a picture gives way to the sound alone. */
function useRecordMedia(recordId: string | undefined) {
  const [ask, setAsk] = useState({ of: recordId, turn: 0, soundOnly: false });
  const [opened, setOpened] = useState<Opened>();
  const [saved, setSaved] = useState<{ of: string; bytes: number | null }>();
  const soundOnly = ask.of === recordId && ask.soundOnly;
  const { turn } = ask;
  // Raised when the sound is let go: an answer asked before then is out of date.
  const epoch = useRef(0);
  // The record on the screen: a copy of another one that ends late says nothing.
  const shown = useRef(recordId);
  shown.current = recordId;
  // Each kind of file is given one copy; none after "Delete audio".
  const tried = useRef(new Set<string>());
  const unwanted = useRef<string>(undefined);
  /** The records whose copy is being made. */
  const making = useRef(new Set<string>());

  /** `null`: no copy was made. */
  const makeCopy = useCallback(async (id: string, from: string, withoutPicture: boolean) => {
    const key = `${id}:${from}`;
    if (unwanted.current === id || tried.current.has(key)) return null;
    tried.current.add(key);
    const asked = epoch.current;
    making.current.add(id);
    try {
      const made = await makePlaybackCopy(id, withoutPicture);
      if (made && asked === epoch.current) setSaved({ of: id, bytes: made.savedBytes });
      return made;
    } catch {
      return null;
    } finally {
      making.current.delete(id);
    }
  }, []);

  // A record that is left does not go on working: the next one is not kept waiting.
  useEffect(() => {
    if (!recordId) return;
    const copies = making.current;
    const asked = tried.current;
    return () => {
      if (!copies.delete(recordId)) return;
      for (const key of asked) if (key.startsWith(`${recordId}:`)) asked.delete(key);
      void cancelPlaybackCopy(recordId).catch(() => {});
    };
  }, [recordId]);

  useEffect(() => {
    if (!recordId) return;
    let current = true;
    const asked = epoch.current;
    const late = () => !current || asked !== epoch.current;
    const show = (next: Omit<Opened, "of">) => {
      if (!late()) setOpened({ of: recordId, ...next });
    };
    void (async () => {
      let found = await openRecordMedia(recordId, soundOnly);
      let moved = Boolean(found?.originalMissing);
      let pictureLost = soundOnly;
      if (found && !late() && (found.wantsCopy || containerUnknown(found.path))) {
        show({ media: null, preparing: true, moved });
        const made = await makeCopy(recordId, found.from, false);
        if (made) {
          // The answer before it may be gone: what there is now is asked for.
          found = await openRecordMedia(recordId, soundOnly || made.soundOnly);
          moved = Boolean(found?.originalMissing);
          pictureLost = pictureLost || made.soundOnly;
        }
      }
      if (!found) return show({ media: null, broken: soundOnly, moved });
      const { convertFileSrc } = await import("@tauri-apps/api/core");
      const copy = found.from === "copy" || found.from === "playback";
      show({
        media: {
          src: convertFileSrc(found.path),
          kind: found.kind,
          copy,
          from: found.from,
          soundStartMs: found.soundStartMs,
        },
        moved,
        pictureLost: pictureLost && found.kind === "audio",
      });
    })().catch((e) => {
      const moved = String(e).startsWith("record-original-missing");
      show({ media: null, broken: soundOnly && !moved, moved });
    });
    return () => {
      current = false;
    };
  }, [recordId, soundOnly, turn, makeCopy]);

  const own = opened && opened.of === recordId ? opened : undefined;
  const media = own?.media;
  const failed = useCallback(() => {
    if (!recordId || !media) return;
    const picture = media.kind === "video";
    const giveUp = () => {
      // Sound that failed has nothing to give way to.
      if (soundOnly || !picture) setOpened({ of: recordId, media: null, broken: true });
      else setAsk((before) => ({ of: recordId, turn: before.turn + 1, soundOnly: true }));
    };
    // The saved audio is what the others give way to.
    if (media.from === "copy") return giveUp();
    const asked = epoch.current;
    // Lets go of the file, which the copy may replace.
    setOpened({ of: recordId, media: null, preparing: true, moved: own?.moved });
    void makeCopy(recordId, media.from ?? "original", media.from === "playback" && picture).then((made) => {
      if (shown.current !== recordId || asked !== epoch.current) return;
      if (!made) return giveUp();
      setAsk((before) => ({ of: recordId, turn: before.turn + 1, soundOnly: made.soundOnly }));
    });
  }, [recordId, soundOnly, media, own?.moved, makeCopy]);

  // An original plays on: "Delete audio" removes only the store's copy.
  const original = media?.copy === false;
  /** Before the sound is deleted: the element must not hold it. */
  const release = useCallback(() => {
    if (!recordId) return () => {};
    unwanted.current = recordId;
    if (original) return () => {};
    epoch.current += 1;
    setOpened({ of: recordId, media: null });
    return () => setAsk((before) => ({ of: recordId, turn: before.turn + 1, soundOnly: false }));
  }, [recordId, original]);
  /** The original was found again: everything is asked anew. */
  const again = useCallback(() => {
    if (!recordId) return;
    tried.current.clear();
    setAsk((before) => ({ of: recordId, turn: before.turn + 1, soundOnly: false }));
  }, [recordId]);
  return {
    media: media ?? null,
    broken: Boolean(own?.broken),
    preparing: Boolean(own?.preparing),
    moved: Boolean(own?.moved),
    pictureLost: Boolean(own?.pictureLost),
    savedBytes: saved && saved.of === recordId ? saved.bytes : undefined,
    failed,
    release,
    again,
  };
}

/** "The original file is not where it was. Locate file…" */
function MovedOriginal({ recordId, onFound }: { recordId: string; onFound: () => void }) {
  const { t } = useTranslation("shell");
  const [state, setState] = useState<"busy" | "different" | "failed">();
  function locate() {
    setState("busy");
    locateRecordMedia(recordId).then(
      (found) => {
        setState(undefined);
        if (found) onFound();
      },
      (e) => setState(String(e).startsWith("record-different-file") ? "different" : "failed"),
    );
  }
  return (
    <p className="record-note record-partial" role="status">
      {t("player.moved")}{" "}
      <button type="button" className="text-link" disabled={state === "busy"} onClick={locate}>
        {t("player.locate")}
      </button>
      {state === "different" || state === "failed" ? (
        <span> {t(state === "different" ? "player.different" : "player.locate_failed")}</span>
      ) : null}
    </p>
  );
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

/** "No saved audio · Download audio" of a record made from a link whose sound did not come. */
function MissingAudio({
  recordId,
  onSaved,
}: {
  recordId: string;
  onSaved: (doc: RecordDoc) => void;
}) {
  const { t } = useTranslation("shell");
  const [state, setState] = useState<"busy" | "failed">();
  // Another record is opened under the same line: its answer is not this one's.
  const current = useRef(recordId);
  current.current = recordId;
  async function fetchAgain() {
    setState("busy");
    try {
      await saveRecordAudioAgain(recordId);
      const doc = await readRecord(recordId);
      setState(undefined);
      if (current.current === recordId && doc) onSaved(doc);
    } catch {
      setState("failed");
    }
  }
  return (
    <p className="record-note" data-testid="record-audio-missing" role="status">
      {t("result.audio_missing")}{" "}
      <button
        type="button"
        className="text-link"
        disabled={state === "busy"}
        onClick={() => void fetchAgain()}
      >
        {t("result.audio_fetch")}
      </button>
      {state === "busy" ? ` ${t("result.audio_fetching")}` : null}
      {state === "failed" ? ` ${t("result.audio_fetch_failed")}` : null}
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
  /** Moves online recognition to Groq and asks for its key (card 162). */
  onSwitchToGroq?: () => void;
  /** Shows and marks the paragraph said at a time. */
  jump?: Jump;
  /** Told when the file read has no words in it. */
  onNoSpeech?: () => void;
  /** Told the stored record of this text. */
  onRecord?: (doc: RecordDoc) => void;
  components?: ComponentsStore;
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
  onSwitchToGroq,
  jump,
  onNoSpeech,
  onRecord,
  components,
}: Props) {
  const { t } = useTranslation("shell");
  const { t: tQueue } = useTranslation("queue");
  const [read, setRead] = useState<{ text?: string; problem?: TextProblem }>({});
  const [copied, setCopied] = useState<"copied" | "copy_failed" | null>(null);
  const asked = useRef(0);
  // Not known yet: undefined.
  const [found, setFound] = useState<FoundRecord>();
  // One source: the setting, not a copy kept in the browser (card 202).
  const stamps = settings.copyWithTimestamps;
  // The record as text, made before it is asked for. `text: null`: it was not made.
  const [made, setMade] = useState<{ of: string; text: string | null }>();
  const [again, setAgain] = useState(0);
  // Of which record: an answer that comes after another one is opened says nothing of it.
  const [exported, setExported] = useState<{ of: string; result: Exported } | null>(null);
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
  // A playback copy made on this screen changes what the record keeps.
  const savedBytes = sound.savedBytes !== undefined ? sound.savedBytes : record?.audioBytes;
  useEffect(() => {
    if (record) onRecord?.(record);
  }, [record, onRecord]);

  // The text of the record was changed on this screen.
  const changed = useCallback((doc: RecordDoc) => {
    setFound((before) => (before?.doc?.id === doc.id ? { ...before, doc } : before));
  }, []);

  // Read ahead: the clipboard is only open while the click is being handled.
  const speakerLabel = t("transcript.speaker", { n: "{n}" });
  const lostLabel = t("transcript.lost", { from: "{from}", to: "{to}" });
  const wantedCopy = record
    ? JSON.stringify([record.id, record.revision, stamps, speakerLabel, lostLabel, again])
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

  /** The text is not ready: the clipboard is taken now and filled when it is. */
  function copyWhenReady(words: () => Promise<string>) {
    setCopied(null);
    new Promise<void>((resolve) => {
      const ready = words();
      resolve(
        typeof ClipboardItem === "undefined"
          ? ready.then((text) => navigator.clipboard.writeText(text))
          : navigator.clipboard.write([
              new ClipboardItem({
                "text/plain": ready.then((text) => new Blob([text], { type: "text/plain" })),
              }),
            ]),
      );
    }).then(
      () => setCopied("copied"),
      () => setCopied("copy_failed"),
    );
  }

  /** A change of the text goes into the copy, also one typed a moment ago. */
  function copyRecord(recordId: string) {
    const stored = editing.store(recordId);
    if (!stored && made && made.of === wantedCopy) {
      copy(made.text);
      return;
    }
    copyWhenReady(async () => {
      if (stored && !(await stored)) throw new Error("not saved");
      const words = await recordClipboardText(recordId, stamps, speakerLabel, lostLabel);
      if (words === null) throw new Error("no text");
      return words;
    });
  }

  /** One copy with or without times; the setting is not touched (card 211). */
  function copyOnce(recordId: string, withTimes: boolean) {
    const stored = editing.store(recordId);
    copyWhenReady(async () => {
      if (stored && !(await stored)) throw new Error("not saved");
      const words = await recordClipboardText(recordId, withTimes, speakerLabel, lostLabel);
      if (words === null) throw new Error("no text");
      return words;
    });
  }

  // With a record the text is here whatever became of the file; only a gone file matters.
  const shownProblem = record && !missing ? undefined : problem;
  const problemNote = shownProblem ? (
    <p className="record-note record-partial" data-testid="text-problem" role="alert">
      {t(`result.problem.${shownProblem}`)}
    </p>
  ) : null;

  // Card 220: a job of the API is repeated by its client, not from the window.
  const redo = (primary: boolean) => item.api ? null : (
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
  const redoNote = item.api ? null : (
    <p className="record-note" id="result-redo-note">
      {t(cloudNow ? "result.redo_note_cloud" : "result.redo_note")}
    </p>
  );
  // How the speech was written: a cloud text says it above, any other under the text.
  const originNote = origin ? (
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
  ) : null;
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
  const shownExport = exported && exported.of === record?.id ? exported.result : undefined;

  return (
    <div className="result">
      {/* Stays in view while the text is scrolled. */}
      {problem && !record ? null : (
        <div ref={setBar} className="record-actions result-actions result-bar" data-testid="result-bar">
          <div className="result-copy-split">
            <button
              type="button"
              className={main ? "primary result-copy" : "result-copy"}
              disabled={record ? !made : found === undefined || text === undefined}
              onClick={() => {
                if (record) copyRecord(record.id);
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
              <ActionMenu
                id="result-copy-list"
                className="result-copy-menu"
                buttonClassName={main ? "primary result-copy-more" : "result-copy-more"}
                ariaLabel={t("result.copy_options")}
                listLabel={t("result.copy_options")}
                label={<span aria-hidden="true">▾</span>}
              >
                {(close) => (
                  <>
                    {/* One-time: the main button and the setting stay as they are. */}
                    <button
                      type="button"
                      aria-describedby="result-stamps-hint"
                      onClick={() => {
                        close();
                        copyOnce(record.id, true);
                      }}
                    >
                      {t("transcript.copy_with_times")}
                    </button>
                    <button
                      type="button"
                      onClick={() => {
                        close();
                        copyOnce(record.id, false);
                      }}
                    >
                      {t("transcript.copy_without_times")}
                    </button>
                    <p className="record-note" id="result-stamps-hint">
                      {t(
                        record.speakers.length > 0
                          ? "transcript.times_hint_speakers"
                          : "transcript.times_hint",
                      )}
                    </p>
                  </>
                )}
              </ActionMenu>
            ) : null}
          </div>
          {record ? (
            <ExportMenu
              key={record.id}
              record={record}
              api={item.api}
              stamps={stamps}
              speakerLabel={speakerLabel}
              lostLabel={lostLabel}
              onDone={(result) => setExported(result && { of: record.id, result })}
              more={(close) => (
                <>
                  <UpdateTextFile
                    key={`update-${record.id}`}
                    record={record}
                    stamps={stamps}
                    speakerLabel={speakerLabel}
                    lostLabel={lostLabel}
                    onStart={close}
                    onDone={(result) => setExported(result && { of: record.id, result })}
                  />
                  {fileGone ? null : (
                    <button
                      type="button"
                      onClick={() => {
                        close();
                        onReveal(path);
                      }}
                    >
                      {tQueue("actions.show_in_folder")}
                    </button>
                  )}
                </>
              )}
            />
          ) : (
            <button type="button" onClick={() => onReveal(path)}>
              {tQueue("actions.show_in_folder")}
            </button>
          )}
          {/* Kept apart from the menus (card 210, decision 7): the file itself is one press away. */}
          {fileGone ? null : (
            <button
              type="button"
              aria-describedby={record?.revision ? "result-file-note" : undefined}
              onClick={() => onOpenFile(path)}
            >
              {tQueue("actions.open_file")}
            </button>
          )}
          {record ? <div className="result-bar-find" ref={setFindSlot} /> : null}
        </div>
      )}
      {(problem && !record) || fileGone ? (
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
      ) : null}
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
      <p
        className={shownExport ? "record-note result-exported" : "sr-only"}
        data-testid="export-status"
        role="status"
      >
        {shownExport
          ? "path" in shownExport
            ? t(`export.${shownExport.kind}`, {
                path: plainPath(shownExport.path),
                name: nameAndFolder(plainPath(shownExport.path)).name,
              })
            : t(item.api && shownExport.kind === "no_times" ? "export.no_times_api" : `export.${shownExport.kind}`)
          : ""}
      </p>
      {record && shownExport?.kind === "changed" ? (
        <button
          type="button"
          onClick={() =>
            void updateTextFile(record, stamps, speakerLabel, lostLabel, true, (result) =>
              setExported(result && { of: record.id, result }),
            )
          }
        >
          {t("export.update_as_new", { name: nameAndFolder(plainPath(shownExport.path)).name })}
        </button>
      ) : null}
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
      {/* Card 162: the cloud model this text came from is being turned off. */}
      {origin === "cloud" ? (
        <CloudModelNotice settings={settings} onSwitch={onSwitchToGroq} />
      ) : null}
      {/* Sent online: said above the text, as it matters. A local origin is under the text. */}
      {origin === "cloud" ? originNote : null}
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
      {sound.preparing ? (
        <p className="record-note" role="status">
          {t("player.preparing")}
        </p>
      ) : null}
      {record && sound.moved ? (
        <MovedOriginal key={record.id} recordId={record.id} onFound={sound.again} />
      ) : null}
      {sound.pictureLost ? (
        <p className="record-note" data-testid="player-sound-only" role="status">
          {t("player.sound_only")}
        </p>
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
            onChange={changed}
            jump={jump}
            toolsSlot={findSlot}
            media={sound.media}
            playerSlot={playerSlot}
            onMediaError={sound.failed}
            components={components}
          />
        </LazyBoundary>
      ) : found !== undefined && text !== undefined ? (
        <Sheet key={text} text={text} jump={jump} />
      ) : found !== undefined && problem ? null : (
        <p className="record-note">{t("result.loading")}</p>
      )}
      {/* What the record keeps, in one place under the text (card 211). */}
      <div className="result-storage" data-testid="result-storage">
        <p className="record-note">
          {t("result.stored")} <span className="record-path">{plainPath(path)}</span>
        </p>
        {record && savedBytes != null ? (
          <SavedAudio
            key={record.id}
            recordId={record.id}
            bytes={savedBytes}
            onDelete={sound.release}
          />
        ) : null}
        {record && savedBytes == null && record.sourceKind === "link" ? (
          <MissingAudio key={record.id} recordId={record.id} onSaved={changed} />
        ) : null}
        {origin !== "cloud" ? originNote : null}
        {/* The file keeps what recognition wrote. */}
        {record?.revision && !fileGone ? (
          <p className="record-note record-partial result-origin" id="result-file-note">
            {t("export.file_note")}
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
        {/* A picture or a document has nothing to hear: no times to promise. */}
        {record && !record.hasTimes && record.madeBy === "imported" && !isImageOrDocument(item.source) ? (
          <p className="record-note" data-testid="text-no-times">
            {t(item.api ? "result.no_times_api" : "result.no_times")}
          </p>
        ) : null}
      </div>
      {/* Last, so that it stays at the foot of the view over the whole text. */}
      <div ref={setPlayerSlot} className="result-player" />
    </div>
  );
}
