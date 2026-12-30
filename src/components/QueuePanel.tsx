import { open } from "@tauri-apps/plugin-dialog";
import type { TFunction } from "i18next";
import {
  type ReactNode,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { useTranslation } from "react-i18next";
import {
  type Blocker,
  type FixTarget,
  oneVideo,
  playlistKind,
  readLinks,
  type SendLine,
  sendLines,
} from "../lib/addInput";
import { GPU_FALLBACK_MARK, redactSecrets } from "../lib/errorCatalog";
import {
  feedEntries,
  folderName,
  hasPendingWork,
  jobKey,
  takeable,
} from "../lib/jobs";
import { DOWNLOAD_PHASES, useApiJobs } from "../lib/apiJobs";
import {
  briefFromTranscript,
  resolveCastboxChannel,
  saveFailedLinks,
  expandMediaPaths,
  scanMediaFolder,
  sessionLogAppendUi,
} from "../lib/invokeSafe";
import {
  fileBasenameNoExt,
  isCastboxChannelUrl,
  isUnsupportedMediaUrl,
  newJobId,
  shortLabel,
} from "../lib/queueUtils";
import { plainPath } from "../lib/plainPath";
import { modeOf, saveChoiceOf, withMode, withSaveChoice } from "../lib/resultPreferences";
import { SPEECH_LANGUAGE_OPTIONS } from "../lib/speechLanguages";
import { speechMismatch } from "../lib/speechMismatch";
import { briefServiceReady, isLocalAddress } from "../lib/briefService";
import { createQueue, recordTitle } from "../lib/queueLifecycle/queue";
import { holdingOf } from "../lib/queueLifecycle/scheduler";
import { tauriStages, tauriStore } from "../lib/queueLifecycle/tauriAdapter";
import type { NewGroup, NewSource, Outcome, QueueLogEntry } from "../lib/queueLifecycle/types";
import type { JobProgressSnapshot, QueueItem, Scenario, SubtaskStatus } from "../types/queue";
import { itemStatus } from "../types/queue";
import type { AppSettings, DependencyReport } from "../types/settings";
import { type JobFilter, NO_FILTER } from "./shell/jobFilter";
import { JobScreen, LazyBoundary, ServiceSetup } from "../lazyScreens";
import { useBatchConfirm } from "./BatchConfirm";
import { Modal } from "./Modal";
import { QueueLoadError } from "./QueueLoadError";
import { pendingSends } from "../lib/sendConsent";
import { useSendConsent } from "./SendConsent";
import {
  AddedList,
  DropOverlay,
  ExampleCards,
  ScenarioSwitch,
  SendLines,
  skipReport,
  SkippedNotice,
  type SkipReport,
} from "./shell/AddScreen";
import { processingOf, waitsForConsent } from "./shell/processing";
import { SaveMenu, type SaveSwitch } from "./shell/SaveMenu";
import { SetupLine } from "./shell/SetupLine";
import { DownloadNote } from "./shell/DownloadNote";
import { lackBesidesDownloads, setupNeedFrom } from "../lib/setupNeed";
import { runDownloads } from "../lib/componentsView";
import { isProbablyWindows } from "../lib/platform";
import { useRunDownloads } from "../lib/useRunDownloads";
import { type FrameNavItem, RecordFeed } from "./shell/RecordFeed";
import { type RecordPrimary, RecordView } from "./shell/RecordView";
import { keyOf, type ComponentsStore } from "../lib/useComponents";
import { Wave } from "./shell/StatusMark";

type Props = {
  settings: AppSettings;
  /** Derived in App from deps + output folder + API key */
  readinessComplete: boolean;
  /** False while `settings` are still the defaults, not what was stored. */
  settingsReady?: boolean;
  ytDlpAvailable?: boolean;
  onOpenOutputSettings?: () => void;
  /** Opens the settings where who recognises the speech is chosen. */
  onOpenEngineSettings?: () => void;
  /** Moves online recognition from OpenAI to Groq (card 162). */
  onSwitchToGroq?: () => void;
  /** Open the settings on the field that solves a failure (card 102). */
  onOpenSetting?: (key: keyof AppSettings | "components") => void;
  /** The components and their downloads, for a failure one of them solves (card 116). */
  components?: ComponentsStore;
  /** What the computer has; a download of a run is not made for what is there (card 219). */
  deps?: DependencyReport | null;
  /** Reads `deps` anew, after those downloads. */
  onDownloaded?: () => Promise<unknown>;
  /** Persist quick Defaults toggles (VTT / video / audio) immediately. */
  onPersistSettings?: (next: AppSettings) => void | Promise<void>;
  /** Kept equal to the log, for the copy button of the settings screen. */
  logLinesRef?: { current: string[] };
  /** Why `readinessComplete` is false. */
  blocker?: Blocker | null;
  /** Open the place where the named lack is fixed. */
  onFix?: (target: FixTarget) => void;
  /** A new number asks for one "Get text" as soon as nothing is lacking (card 115). */
  startRequest?: number;
  /** Whether a record is being worked on: what it uses must not be replaced meanwhile. */
  onBusyChange?: (busy: boolean) => void;
  /** The frame of the app (card 204): the feed stands in its left column, with the name over it and places under it. */
  frame?: {
    host: HTMLElement | null;
    brand: ReactNode;
    nav: readonly FrameNavItem[];
    /** A record or "new" was chosen in the feed. */
    onChosen: () => void;
  };
};

const MAX_LOG = 200;
/** Kept by the window: there has been a record here. */
const HAD_RECORDS = "v2t.hadRecords";

function queueLogLine(entry: QueueLogEntry, t: TFunction<"queue">): string {
  switch (entry.kind) {
    case "stageError":
      return `Error [${entry.stage}]: ${entry.message} — ${entry.label}`;
    case "releaseError":
      return `Error [release]: ${entry.message} — ${entry.label}`;
    case "saveFailed":
      return `Error [save]: ${entry.error}`;
    case "loadFailed":
      return t("msg.queue_load_failed", { error: entry.error });
    case "restored":
      return t("msg.queue_restored", { count: entry.count });
    case "unreadRows":
      return t("msg.queue_unread_rows", { count: entry.count });
    case "summaryNotConfigured":
      return t("msg.summary_not_configured", { label: entry.label });
    case "missing":
      return t(`msg.missing_${entry.code}`, { label: entry.label });
    case "briefStarted":
      return `Brief: generating design doc for ${entry.label}…`;
    case "briefSaved":
      return `Brief: PDF saved → ${entry.path}`;
    case "briefCancelled":
      return `Brief: cancelled for ${entry.label}`;
    case "briefFailed":
      // Rust refuses a transcript file with a code in front of the English text.
      if (entry.message.startsWith("transcript-not-utf8:")) {
        return t("msg.brief_not_utf8", { label: entry.label });
      }
      if (entry.message.startsWith("transcript-too-large:")) {
        return t("msg.brief_too_large", { label: entry.label });
      }
      return `Brief: failed for ${entry.label}: ${entry.message}`;
  }
}

/** Whether the speech of these rows was, or is going to be, recognised on this
 * computer. */
function recognisedHere(rows: readonly QueueItem[], settings: AppSettings): boolean {
  const here =
    settings.transcriptionMode !== "httpApi" || isLocalAddress(settings.apiBaseUrl);
  if (rows.length === 0) return here;
  return rows.every((it) => (it.transcribe.status === "done" ? it.madeBy === "local" : here));
}

function shortOutputFolder(path: string | null | undefined, fallback: string): string {
  const trimmed = path?.trim();
  if (!trimmed) return fallback;
  const parts = trimmed.replace(/\\/g, "/").split("/").filter(Boolean);
  if (parts.length === 0) return fallback;
  if (parts.length === 1) return parts[0];
  return parts.slice(-2).join("\\");
}

function joinPaths(a: string, b: string): string {
  const left = a.trim().replace(/[\\\/]+$/, "");
  const right = b.trim().replace(/^[\\\/]+/, "");
  return `${left}\\${right}`;
}

/** Whether pressing Start would send anything off this computer. */
const sendsOut = (lines: readonly SendLine[]) => lines.some((line) => "to" in line);

const LINE_KIND = {
  audioGoes: "recognition",
  imagesGo: "images",
  summaryGoes: "summary",
} as const;

/** Card 207: the consent window already names every send of these lines, so the
 * size question of a batch would only ask the same thing a second time. A send
 * that needs no new yes keeps the batch question. */
async function consentCoversLines(
  settings: AppSettings,
  sources: string[],
  summary: boolean,
  lines: readonly SendLine[],
): Promise<boolean> {
  const waiting = await pendingSends(settings, sources, summary);
  return lines.every(
    (line) => !("to" in line) || waiting.some((send) => send.kind === LINE_KIND[line.key]),
  );
}

/** The progress to show for a row: what belongs to the stage it is in now. */
function progressOf(
  item: QueueItem,
  snapshot: JobProgressSnapshot | undefined,
  briefRunning: boolean,
): JobProgressSnapshot | undefined {
  if (!snapshot) return undefined;
  if (item.acquire.status !== "done") {
    return item.acquire.status === "running" ? snapshot : undefined;
  }
  if (briefRunning) return snapshot.phase.startsWith("brief-") ? snapshot : undefined;
  return item.transcribe.status === "running" && !DOWNLOAD_PHASES.has(snapshot.phase)
    ? snapshot
    : undefined;
}

/** Match a log line emitted from the queue-job-progress listener that carries
 * a yt-dlp `[download] N% …` bucket. Used by the "Show download percentages"
 * checkbox to filter out the noisy progress chatter while keeping everything
 * else (item count, extract-audio, errors, etc.) visible. */
const YT_DLP_PERCENT_LINE_RE = /^\[\d{2}:\d{2}:\d{2}\] \[yt-dlp(?:-video)?\] \d+%/;

/** A command of closing the window. */
async function tellRust(command: "confirm_close" | "close_question_shown" | "close_question_stay") {
  const { invoke } = await import("@tauri-apps/api/core");
  await invoke(command);
}

export function QueuePanel({
  settings,
  readinessComplete,
  settingsReady = true,
  ytDlpAvailable = true,
  onOpenOutputSettings,
  onOpenEngineSettings,
  onSwitchToGroq,
  onOpenSetting,
  components,
  deps = null,
  onDownloaded,
  onPersistSettings,
  blocker,
  onFix,
  logLinesRef,
  startRequest = 0,
  onBusyChange,
  frame,
}: Props) {
  const { t } = useTranslation("queue");
  const { t: tShell } = useTranslation("shell");
  const consent = useSendConsent(onOpenEngineSettings);
  const batch = useBatchConfirm();
  /** The window that chooses the summary service; the record it was asked from. */
  const [setup, setSetup] = useState<{ itemId?: string } | null>(null);
  /** The settings as they are now, for work that ends long after it began. */
  const settingsNow = useRef(settings);
  settingsNow.current = settings;
  const { recursiveFolderScan } = settings;
  const [urlDraft, setUrlDraft] = useState("");
  const [batchLanguage, setBatchLanguage] = useState<string | null>(
    settings.language,
  );
  const [logLines, setLogLines] = useState<string[]>([]);
  const [itemProgress, setItemProgress] = useState<
    Record<string, JobProgressSnapshot>
  >({});
  /** Records whose graphics card was given up on in this session. */
  const [gpuFellBack, setGpuFellBack] = useState<ReadonlySet<string>>(new Set());
  /** The row whose Retry could not delete its old files. */
  const [retryError, setRetryError] = useState<QueueItem | null>(null);
  useEffect(() => {
    if (logLinesRef) logLinesRef.current = logLines;
  }, [logLines, logLinesRef]);
  /** What the last "Save broken links" did. */
  const [brokenSaved, setBrokenSaved] = useState<{ file: string; count: number | null } | null>(
    null,
  );
  /** The chosen record or job (`jobKey`), "new" for the add screen; null until
   * the user chooses. */
  const [choice, setChoice] = useState<string | null>(null);
  const [sheetOpen, setSheetOpen] = useState(false);
  const [confirmingClear, setConfirmingClear] = useState(false);
  /** How many times closing was asked about; 0 while no question is shown. */
  const [closeAsked, setCloseAsked] = useState(0);
  const [closeFailed, setCloseFailed] = useState(false);
  /** Finished records whose source was just added again. */
  const [existingIds, setExistingIds] = useState<string[]>([]);
  /** "Get text" or "Summary" for what is added next. */
  const [scenario, setScenario] = useState<Scenario>(modeOf(settings));
  const [wholePlaylist, setWholePlaylist] = useState(false);
  const [dragging, setDragging] = useState(false);
  /** What the last folder or drop left out. */
  const [skipped, setSkipped] = useState<SkipReport | null>(null);
  /** How many were dropped while a record was open. */
  const [droppedBehind, setDroppedBehind] = useState(0);
  /** The summary of a transcript file; null while none was asked. */
  const [fileSummary, setFileSummary] = useState<
    { state: "running" } | { state: "done"; path: string } | { state: "failed"; text: string } | null
  >(null);
  /** The job of the last add: what was said about that add is read on its screen. */
  const [addedJob, setAddedJob] = useState<string | null>(null);
  /** Records of jobs the user took the tick from. */
  const [unticked, setUnticked] = useState<ReadonlySet<string>>(new Set());
  const [jobFilters, setJobFilters] = useState<Record<string, JobFilter>>({});
  /** Where the focus goes between a job and one of its records. */
  const [jobFocus, setJobFocus] = useState<{ to: "record" | "row"; id: string } | null>(null);
  /** The scenario switch as it was pressed here; a job starts as text without that. */
  const pickedScenario = useRef<Scenario | null>(null);
  /** Card 219: what was asked for when a press downloads first. */
  const fetcher = useRunDownloads<{ ids: string[]; job: boolean }>(components, onDownloaded);
  /** A second press while the first is still being taken in adds nothing. */
  const submitting = useRef(false);
  const choiceRef = useRef<string | null>(null);
  choiceRef.current = choice;
  const mountedRef = useRef(true);
  const queueLogRef = useRef<(entry: QueueLogEntry) => void>(() => {});
  // The only owner of the queue state; the panel reads snapshots of it.
  const [queue] = useState(() =>
    createQueue({
      stages: tauriStages,
      store: {
        load: tauriStore.load,
        // A save still waiting when the panel goes away is dropped.
        save: async (rows) => {
          if (mountedRef.current) await tauriStore.save(rows);
        },
      },
      newId: newJobId,
      log: (entry) => queueLogRef.current(entry),
    }),
  );
  const {
    items,
    load: queueLoad,
    running: queueRunning,
    busyItemIds,
    briefItemIds: briefRetries,
    runItemIds,
  } = useSyncExternalStore(queue.subscribe, queue.getSnapshot);
  // Card 220: the jobs of the REST API stand in the same list.
  const api = useApiJobs();
  const records = useMemo(
    () => [...items, ...api.shown.map((entry) => entry.item)],
    [items, api.shown],
  );
  const apiProgress = Object.fromEntries(
    api.shown.flatMap(({ view }) => (view.progress ? [[view.id, view.progress]] : [])),
  );
  const snapshotOf = (id: string) => apiProgress[id] ?? itemProgress[id];
  const apiCount = (status: string) =>
    api.shown.filter((entry) => entry.view.status === status).length;
  const apiQueue = {
    running: apiCount("running"),
    waiting: apiCount("queued"),
    done: apiCount("done"),
  };

  const appendLog = useCallback((words: string) => {
    // The log is a detail too: keys and tokens stay out of it and of its file.
    const line = plainPath(redactSecrets(words));
    const ts = new Date().toISOString().slice(11, 19);
    const formatted = `[${ts}] ${line}`;
    setLogLines((prev) => {
      const next = [...prev, formatted];
      return next.length > MAX_LOG ? next.slice(-MAX_LOG) : next;
    });
    void sessionLogAppendUi(line);
  }, []);

  queueLogRef.current = (entry) => appendLog(queueLogLine(entry, t));

  // TASK-Q2-6: restore the queue from SQLite. Start is off while reading, and
  // Retry is off while the queue is running.
  useEffect(() => {
    mountedRef.current = true;
    void queue.load();
    return () => {
      mountedRef.current = false;
    };
  }, [queue]);

  const queueLoadError = queueLoad.status === "ready" ? null : queueLoad.error;

  // Rows of an older queue take the switch, once it is the stored one.
  useEffect(() => {
    if (!settingsReady || queueLoad.status !== "ready") return;
    queue.applyDefaultScenario(modeOf(settings));
  }, [queue, queueLoad.status, settings.generateBrief, settingsReady]);

  useEffect(() => {
    setBatchLanguage(settings.language);
  }, [settings.language]);

  // The global switch is only the default of the next record.
  useEffect(() => {
    setScenario(modeOf({ generateBrief: settings.generateBrief }));
  }, [settings.generateBrief]);

  const addItems = useCallback(
    /** `behind`: an open record stays on the screen. `group`: several records
     * of it are one job, and its screen is opened. */
    (incoming: NewSource[], behind = false, group?: NewGroup) => {
      const { added, existing } = queue.add(
        incoming,
        batchLanguage,
        scenario,
        group && { scenario: pickedScenario.current ?? "text", ...group },
      );
      setExistingIds(existing);
      const rows = queue.getSnapshot().items;
      const job = rows.find((it) => it.id === added[0])?.groupId;
      setAddedJob(job ?? null);
      const open = feedEntries(rows).some((entry) => entry.key === choiceRef.current);
      if (job) setChoice(jobKey(job));
      else if (behind && open) setDroppedBehind((count) => count + added.length);
      // What was just added is shown on the add screen, ready to start.
      else setChoice("new");
      return { added, job };
    },
    [batchLanguage, queue, scenario],
  );

  const changeItemLanguage = useCallback(
    (itemId: string, next: string | null) => {
      queue.setLanguage(itemId, next);
    },
    [queue],
  );

  const onPathsDropped = useCallback(
    (paths: string[]) => {
      void (async () => {
        appendLog(t("msg.expanding_drop", { count: paths.length }));
        const expanded = await expandMediaPaths(paths, recursiveFolderScan);
        if (!expanded) {
          // Fallback: enqueue paths as files (legacy / non-Tauri).
          const incoming = paths.map((source) => ({
            kind: "file" as const,
            source,
            displayLabel: fileBasenameNoExt(source),
          }));
          addItems(incoming, true, {});
          appendLog(t("msg.added_paths_drop", { count: incoming.length }));
          return;
        }
        setSkipped(skipReport(expanded));
        for (const folder of expanded.emptyFolders) {
          appendLog(
            t("msg.drop_empty_folder", { path: shortLabel(folder, 80) }),
          );
        }
        for (const skipped of expanded.skippedNonMedia) {
          appendLog(
            t("msg.drop_skipped_non_media", {
              path: shortLabel(skipped, 80),
            }),
          );
        }
        for (const err of expanded.errors) {
          appendLog(t("msg.drop_expand_error", { detail: err }));
        }
        if (expanded.files.length === 0) {
          appendLog(t("msg.no_media_found"));
          return;
        }
        addItems(
          expanded.files.map((source) => ({
            kind: "file" as const,
            source,
            displayLabel: fileBasenameNoExt(source),
          })),
          true,
          // One folder dropped gives the job its name.
          {
            title:
              paths.length === 1 && !expanded.files.includes(paths[0])
                ? folderName(plainPath(paths[0]))
                : undefined,
          },
        );
        appendLog(t("msg.added_paths_drop", { count: expanded.files.length }));
      })();
    },
    [addItems, appendLog, recursiveFolderScan, t],
  );

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    const ac = new AbortController();
    void import("@tauri-apps/api/webview")
      .then(({ getCurrentWebview }) =>
        getCurrentWebview().onDragDropEvent((event) => {
          if (ac.signal.aborted) return;
          const { type } = event.payload;
          setDragging(type === "enter" || type === "over");
          if (event.payload.type === "drop") {
            onPathsDropped(event.payload.paths);
          }
        }),
      )
      .then((fn) => {
        // Closed before the subscription arrived: release it now (card 131).
        if (ac.signal.aborted) fn();
        else unlisten = fn;
      })
      .catch(() => {
        /* web / tests without Tauri */
      });
    return () => {
      ac.abort();
      unlisten?.();
    };
  }, [onPathsDropped]);

  useEffect(() => {
    let unlistenProgress: (() => void) | undefined;
    let unlistenPipeline: (() => void) | undefined;
    let unlistenPlaylist: (() => void) | undefined;
    let unlistenSubtask: (() => void) | undefined;
    let unlistenReason: (() => void) | undefined;
    let unlistenClose: (() => void) | undefined;
    const ac = new AbortController();
    void import("@tauri-apps/api/event")
      .then(async ({ listen }) => {
        const u1 = await listen<{
          jobId: string;
          phase: string;
          message: string;
          subtaskIndex?: number;
          subtaskTotal?: number;
          subtaskPercent?: number;
        }>("queue-job-progress", (ev) => {
          if (ac.signal.aborted) return;
          const p = ev.payload;
          appendLog(`[${p.phase}] ${p.message}`);
          if (p.jobId && p.message?.includes(GPU_FALLBACK_MARK)) {
            setGpuFellBack((ids) => new Set(ids).add(p.jobId));
          }
          // The text is written and the summary made with it is not.
          if (p.jobId && (p.phase === "brief-warn" || p.phase === "brief-error")) {
            queue.applyBackendEvent({ type: "summaryFailed", jobId: p.jobId, detail: p.message });
          }
          if (p.jobId) {
            setItemProgress((prev) => ({
              ...prev,
              [p.jobId]: {
                phase: p.phase,
                message: p.message,
                subtaskIndex: p.subtaskIndex,
                subtaskTotal: p.subtaskTotal,
                subtaskPercent: p.subtaskPercent,
              },
            }));
          }
        });
        const u2 = await listen<{
          jobId: string;
          label: string;
          message: string;
        }>("pipeline-log", (ev) => {
          if (ac.signal.aborted) return;
          appendLog(`[${ev.payload.label}] ${ev.payload.message}`);
        });
        const u3 = await listen<{
          jobId: string;
          playlistTitle?: string | null;
          subtasks: Array<{
            id: string;
            index: number;
            title: string;
            originalUrl: string;
          }>;
        }>("playlist-resolved", (ev) => {
          if (ac.signal.aborted) return;
          const { jobId, playlistTitle, subtasks } = ev.payload;
          if (!jobId || !Array.isArray(subtasks) || subtasks.length === 0) return;
          queue.applyBackendEvent({
            type: "playlistResolved",
            jobId,
            playlistTitle,
            subtasks: subtasks.map(({ id, index, title, originalUrl }) => ({
              id,
              index,
              title,
              originalUrl,
            })),
          });
        });
        const u4 = await listen<{
          jobId: string;
          subtaskIndex: number;
          status: SubtaskStatus;
          reason?: string | null;
        }>("subtask-status", (ev) => {
          if (ac.signal.aborted) return;
          const { jobId, subtaskIndex, status, reason } = ev.payload;
          if (!jobId || !subtaskIndex) return;
          queue.applyBackendEvent({
            type: "subtaskStatus",
            jobId,
            subtaskIndex,
            status,
            reason,
          });
        });
        const u5 = await listen<{
          jobId: string;
          field: string;
          reasonCode: string;
        }>("setting-not-applied", (ev) => {
          if (ac.signal.aborted) return;
          const { jobId, field, reasonCode } = ev.payload;
          if (!jobId || !field) return;
          appendLog(
            reasonCode === "accelerationFailed"
              ? t("msg.acceleration_failed")
              : reasonCode === "audioShorterThanHeader"
                ? t("msg.audio_short")
                : t("msg.setting_not_applied", {
                  what: t(`not_applied.${field}`, { defaultValue: field }),
                  why: t(`not_applied.${reasonCode}`, { defaultValue: reasonCode }),
                }),
          );
          queue.applyBackendEvent({ type: "settingNotApplied", jobId, field, reasonCode });
        });
        // Rust holds the window open while work goes on and asks here (card 97).
        const u6 = await listen("close-while-busy", () => {
          if (!ac.signal.aborted) setCloseAsked((n) => n + 1);
        });
        return [u1, u2, u3, u4, u5, u6] as const;
      })
      .then((tuple) => {
        // Closed before the subscriptions arrived: release them now (card 131).
        if (ac.signal.aborted && tuple) for (const fn of tuple) fn();
        else if (tuple) {
          unlistenProgress = tuple[0];
          unlistenPipeline = tuple[1];
          unlistenPlaylist = tuple[2];
          unlistenSubtask = tuple[3];
          unlistenReason = tuple[4];
          unlistenClose = tuple[5];
        }
      })
      .catch(() => {
        /* web / e2e without Tauri */
      });
    return () => {
      ac.abort();
      unlistenProgress?.();
      unlistenPipeline?.();
      unlistenPlaylist?.();
      unlistenSubtask?.();
      unlistenReason?.();
      unlistenClose?.();
    };
  }, [appendLog, queue, t]);

  // Said after the question is drawn: Rust closes over a page that stays silent.
  useEffect(() => {
    if (closeAsked > 0) void tellRust("close_question_shown").catch(() => {});
  }, [closeAsked]);

  function stay() {
    setCloseAsked(0);
    void tellRust("close_question_stay").catch(() => {});
  }

  /** Nothing new is started on the way out; Rust then closes the window. */
  async function stopAndClose() {
    setCloseAsked(0);
    setCloseFailed(false);
    queue.stop("all");
    try {
      await tellRust("confirm_close");
    } catch (error) {
      appendLog(`[close] ${String(error)}`);
      setCloseFailed(true);
    }
  }

  // Ctrl+V anywhere in the window puts a link into the link field.
  useEffect(() => {
    function onPaste(event: ClipboardEvent) {
      const target = event.target as HTMLElement | null;
      if (target?.closest?.("input, textarea, select, [contenteditable], [aria-modal='true']")) return;
      const { links } = readLinks(event.clipboardData?.getData("text") ?? "");
      if (links.length === 0) return;
      event.preventDefault();
      setUrlDraft((draft) => [draft.trim(), ...links].filter(Boolean).join("\n"));
      setChoice("new");
    }
    document.addEventListener("paste", onPaste);
    return () => document.removeEventListener("paste", onPaste);
  }, []);

  async function addUrlsFromDraft() {
    const { links, notLinks } = readLinks(urlDraft);
    // The window takes one video of a link that names a playlist (REST: as before).
    const lines = links.map((link) =>
      playlistKind(link) === "videoInList" && !wholePlaylist ? oneVideo(link) : link,
    );
    if (lines.length === 0) return [];

    let toAdd: NewSource[] = [];
    const added: string[] = [];
    let channelJob: string | undefined;
    const addLinks = (incoming: NewSource[], group?: NewGroup) => {
      if (incoming.length === 0) return;
      const taken = addItems(incoming, false, group);
      added.push(...taken.added);
      channelJob = taken.job ?? channelJob;
      appendLog(t("msg.added_urls", { count: incoming.length }));
    };

    for (const source of lines) {
      if (isCastboxChannelUrl(source)) {
        appendLog(t("msg.expanding_castbox", { url: shortLabel(source, 64) }));
        try {
          const ch = await resolveCastboxChannel(source);
          // A channel is a job of its own; the links before it go first.
          addLinks(toAdd);
          toAdd = [];
          addLinks(
            ch.episodes.map((ep) => ({
              kind: "url",
              source: ep.url,
              displayLabel: ep.title.trim() || shortLabel(ep.url),
            })),
            { title: ch.title.trim() || undefined },
          );
          appendLog(
            t("msg.expanded_castbox", {
              title: ch.title,
              count: ch.episodes.length,
            }),
          );
        } catch (e) {
          const msg = e instanceof Error ? e.message : String(e);
          appendLog(t("msg.expand_castbox_failed", { error: msg }));
        }
        continue;
      }
      toAdd.push({
        kind: "url",
        source,
        displayLabel: shortLabel(source),
      });
    }

    addLinks(toAdd);
    if (channelJob) setChoice(jobKey(channelJob));
    if (added.length === 0) return added;
    setUrlDraft(notLinks.join("\n"));
    setWholePlaylist(false);
    return added;
  }

  /** One press at a time, until the work is done or says it is under way. */
  async function oncePressed(work: (release: () => void) => Promise<unknown>) {
    if (submitting.current) return;
    submitting.current = true;
    const release = () => {
      submitting.current = false;
    };
    try {
      await work(release);
    } finally {
      release();
    }
  }

  /** The main button: what is typed is added, then everything listed starts.
   * `asked`: what was to start before the downloads of card 219. */
  const getText = (asked?: string[]) =>
    oncePressed(async (release) => {
      const added = !asked && onAdd ? await addUrlsFromDraft() : [];
      let only = asked ?? jobTake?.map((it) => it.id);
      // The episodes of a channel typed here are a job, and were asked for too.
      if (!only && added.length > 0) {
        const rows = queue.getSnapshot().items;
        const loose = rows.filter((it) => !it.groupId && canStart(it));
        only = [...new Set([...loose.map((it) => it.id), ...added])];
      }
      // A start from the add screen opens what it started: otherwise nothing on
      // the screen shows that work has begun.
      const fromAdd = !jobTake && !queue.getSnapshot().items.some((it) => it.id === choiceRef.current);
      // A running queue must not keep "Only add" waiting.
      await startQueue(only, (ids) => {
        release();
        // With more rows waiting the add screen stays: its list and switches are still of use.
        // Records of jobs wait on their own screens.
        const others = queue
          .getSnapshot()
          .items.filter((it) => !it.groupId && !ids.includes(it.id) && hasPendingWork(it));
        const alone = ids.length === 1 && others.length === 0;
        if (!fromAdd || !alone || !queue.getSnapshot().running) return;
        const first = queue.getSnapshot().items.find((it) => it.id === ids[0]);
        if (first) setChoice(first.groupId ? jobKey(first.groupId) : first.id);
      });
    });

  const startJob = (ids: string[]) => oncePressed((release) => startQueue(ids, release));

  const canDownload = (item: QueueItem) => item.kind !== "url" || ytDlpAvailable;

  /** The failed files of a job again, under the same rules as a start. */
  const retryFailed = (ids: string[]) =>
    oncePressed((release) => {
      setRetryError(null);
      return startQueue(ids, release, {
        takes: (item) =>
          itemStatus(item) === "error" &&
          (canDownload(item) || (item.acquire.status === "done" && holdingOf(item) !== null)),
        apply: async (id) => {
          const item = queue.getSnapshot().items.find((it) => it.id === id);
          if (!item) return;
          const stage = item.acquire.status === "done" ? "transcribe" : "acquire";
          const outcome = await queue.retry(id, stage);
          if (!outcome.ok) {
            if (outcome.reason === "releaseFailed") setRetryError(item);
            return;
          }
          // Nothing is left to show as failed: the column shows every state again.
          const job = item.groupId;
          if (job) {
            setJobFilters((all) =>
              all[job]?.state === "error"
                ? { ...all, [job]: { ...all[job], state: "" } }
                : all,
            );
          }
        },
      });
    });

  async function removeJob(groupId: string, ids: string[]) {
    setRetryError(null);
    if (ids.every((id) => records.find((it) => it.id === id)?.api)) {
      api.remove(ids);
      setChoice("new");
      return;
    }
    const kept = await queue.removeMany(ids);
    forgetProgress(ids.filter((id) => !kept.includes(id)));
    const stays = queue.getSnapshot().items.find((it) => kept.includes(it.id));
    if (stays) setRetryError(stays);
    else setChoice((current) => (current === jobKey(groupId) ? "new" : current));
  }

  const addToList = () => oncePressed(addUrlsFromDraft);

  /** A summary of a transcript that already exists; nothing is recognised. */
  const summariseFile = () =>
    oncePressed(async () => {
      const path = await open({
        multiple: false,
        filters: [{ name: "TXT, SRT, VTT", extensions: ["txt", "srt", "vtt"] }],
      });
      if (typeof path !== "string") return;
      // Nothing says where this text was recognised: nothing is claimed.
      const ask = { summary: true, only: "summary" as const, refusal: "text" as const };
      if (!(await consent.ensure(settings, [path], ask))) return;
      setFileSummary({ state: "running" });
      const label = path.split(/[\\/]/).pop() || path;
      try {
        const pdf = await briefFromTranscript(newJobId(), path, settings);
        setFileSummary({ state: "done", path: pdf });
        appendLog(queueLogLine({ kind: "briefSaved", label, path: pdf }, t));
      } catch (e) {
        const message = e instanceof Error ? e.message : String(e);
        const text = plainPath(
        redactSecrets(queueLogLine({ kind: "briefFailed", label, message }, t)),
      );
        setFileSummary({ state: "failed", text });
        appendLog(text);
      }
    });

  /** The add screen speaks for the records that came from no job. */
  function setLooseScenario(next: Scenario) {
    const rows = queue.getSnapshot().items;
    const unstarted = rows.filter(
      (it) =>
        !it.groupId &&
        it.acquire.status === "pending" &&
        it.transcribe.status === "pending",
    );
    queue.setScenario(unstarted.map((it) => it.id), next);
  }

  function chooseScenario(next: Scenario) {
    pickedScenario.current = next;
    setScenario(next);
    setLooseScenario(next);
    // The mode is remembered: the next start opens with it.
    const remembered = withMode(settings, next);
    if (remembered !== settings) void onPersistSettings?.(remembered);
  }

  /** The language of the recording applies to what is listed and added next. */
  function chooseLanguage(next: string | null) {
    setBatchLanguage(next);
    for (const item of listed) queue.setLanguage(item.id, next);
  }

  function setLanguages(ids: readonly string[], next: string | null) {
    for (const id of ids) queue.setLanguage(id, next);
  }

  function tickRecords(ids: readonly string[], ticked: boolean) {
    setUnticked((old) => {
      const next = new Set(old);
      for (const id of ids) {
        if (ticked) next.delete(id);
        else next.add(id);
      }
      return next;
    });
  }

  /** Card 138: the language heard by detection, for the records it looks wrong for. */
  function detectFor(records: readonly QueueItem[]) {
    if (!scopeJob && !own && records.some((it) => it.language === batchLanguage)) setBatchLanguage(null);
    for (const item of records) queue.setLanguage(item.id, null);
  }

  async function addFolder() {
    const dir = await open({ directory: true, multiple: false });
    if (typeof dir !== "string" || !dir.trim()) return;
    appendLog(t("msg.scanning_folder", { path: shortLabel(dir, 80) }));
    // Expanding says how many files were left out; scanning alone does not.
    const expanded = await expandMediaPaths([dir.trim()], recursiveFolderScan);
    const files = expanded?.files ?? (await scanMediaFolder(dir.trim(), recursiveFolderScan));
    setSkipped(expanded ? skipReport(expanded) : null);
    if (!files || files.length === 0) {
      appendLog(t("msg.no_media_found"));
      return;
    }
    addItems(
      files.map((source) => ({
        kind: "file" as const,
        source,
        displayLabel: fileBasenameNoExt(source),
      })),
      false,
      { title: folderName(plainPath(dir.trim())) },
    );
    appendLog(t("msg.enqueued_folder", { count: files.length }));
  }

  async function addFilesViaDialog() {
    const picked = await open({
      multiple: true,
      filters: [
        {
          // Recordings, and the images and documents text is read from.
          name: "Media",
          extensions: [
            "mp4",
            "mkv",
            "mov",
            "webm",
            "avi",
            "wmv",
            "m4v",
            "mp3",
            "wav",
            "m4a",
            "flac",
            "ogg",
            "opus",
            "aac",
            "wma",
            "jpg",
            "jpeg",
            "png",
            "gif",
            "webp",
            "bmp",
            "tiff",
            "tif",
            "pdf",
            "docx",
          ],
        },
      ],
    });
    if (picked === null) return;
    const list = Array.isArray(picked) ? picked : [picked];
    if (list.length === 0) return;
    addItems(
      list.map((source) => ({
        kind: "file" as const,
        source,
        displayLabel: fileBasenameNoExt(source),
      })),
      false,
      {},
    );
    appendLog(t("msg.added_files_picker", { count: list.length }));
  }

  function stop(scope: "downloads" | "transcription" | "all") {
    if (!queue.getSnapshot().running) return;
    queue.stop(scope);
    appendLog(t("msg.stop_requested"));
  }

  /** Whether the next Start would take this row. */
  const canStart = (item: QueueItem) =>
    hasPendingWork(item) &&
    (ytDlpAvailable || item.kind !== "url" || item.acquire.status === "done");

  /** What a start has to do to a record before it can run it. It is done only
   * once everything is agreed to. */
  type Change = {
    takes: (item: QueueItem) => boolean;
    apply: (itemId: string) => void | Promise<void>;
  };

  /** Ask for consent where needed, then run the rows of `only`; without it, every
   * row in no job that can start. */
  async function startQueue(
    only?: readonly string[],
    launched?: (ids: string[]) => void,
    change?: Change,
  ) {
    const current = queue.getSnapshot();
    if (current.running) {
      appendLog(t("msg.queue_already_running"));
      return;
    }
    const pending = current.items.filter((it) =>
      only
        ? only.includes(it.id) && (change ? change.takes(it) : takeable(it, ytDlpAvailable))
        : !it.groupId && canStart(it),
    );
    if (pending.length === 0) {
      appendLog(t("msg.nothing_to_run"));
      return;
    }
    // A model that is not set up is sent nothing: no question about it.
    let summary =
      briefServiceReady(settings) && pending.some((it) => it.scenario === "summary");
    // Only this answer takes a summary away: a service that is not set up does not.
    let textsChosen = false;
    const sources = pending.map((it) => it.source);
    // A finished record that is to be made again is heard again.
    const speechStays = recognisedHere(
      pending.map((it) => ({ ...it, transcribe: { ...it.transcribe, status: "pending" as const } })),
      settings,
    );
    const lines = sendLines(settings, sources, summary);
    if (
      pending.length > 1 &&
      sendsOut(lines) &&
      !(await consentCoversLines(settings, sources, summary, lines))
    ) {
      const textsOnly = lines.every((line) => !("to" in line) || line.key === "summaryGoes");
      const answer = await batch.ask(pending.length, lines, textsOnly);
      if (answer === "cancel") return;
      if (answer === "textsOnly") {
        textsChosen = true;
        summary = false;
      }
    }
    // What was asked about; the switch can still be flipped while the consent is read.
    const ids = pending.map((it) => it.id);
    const withSummary = textsChosen
      ? []
      : pending.filter((it) => it.scenario === "summary").map((it) => it.id);
    if (!(await consent.ensure(settings, sources, { summary, speechStays }))) return;
    if (change) {
      // What could not be run now is not touched.
      const now = queue.getSnapshot();
      if (now.running || now.busyItemIds.size > 0 || !settings.outputDir?.trim()) {
        const reason = now.running ? "running" : now.busyItemIds.size > 0 ? "busy" : "notAllowed";
        appendLog(t("msg.start_refused", { reason: refusalText(reason) }));
        return;
      }
      for (const id of ids) await change.apply(id);
    }
    // A stopped record among them goes on; for the others this does nothing.
    for (const id of ids) queue.resume(id);
    queue.setScenario(withSummary, "summary");
    queue.setScenario(
      ids.filter((id) => !withSummary.includes(id)),
      "text",
    );
    const run = queue.start(settings, {
      canDownloadUrls: ytDlpAvailable,
      // Only what was counted: not what was added or retried while a question was open.
      only: ids,
    });
    // A refused start never becomes running: nothing began.
    if (queue.getSnapshot().running) {
      appendLog(t("msg.starting_queue", { count: pending.length }));
    }
    launched?.(ids);
    const outcome = await run;
    appendLog(
      outcome.ok
        ? t("msg.queue_idle")
        : t("msg.start_refused", { reason: refusalText(outcome.reason) }),
    );
    await askForWaiting(new Set(ids));
  }

  /** Rows of a run whose summary was refused for want of a permission (the
   * choice changed while it ran): one question, then their summaries. */
  async function askForWaiting(ran: ReadonlySet<string>) {
    const waiting = queue.getSnapshot().items.filter((it) => ran.has(it.id) && waitsForConsent(it));
    const now = settingsNow.current;
    if (waiting.length === 0 || !briefServiceReady(now)) return;
    const sources = waiting.map((it) => it.source);
    const speechStays = waiting.every((it) => it.madeBy === "local");
    // The text is there: only the summaries of these rows can go.
    const lines = sendLines(now, sources, true).filter((line) => line.key === "summaryGoes");
    if (
      waiting.length > 1 &&
      lines.length > 0 &&
      !(await consentCoversLines(now, sources, true, lines))
    ) {
      if ((await batch.ask(waiting.length, lines, false)) !== "send") return;
    }
    const ask = { summary: true, only: "summary" as const, speechStays, refusal: "text" as const };
    if (!(await consent.ensure(now, sources, ask))) return;
    for (const item of waiting) await queue.makeSummary(item.id, now);
  }

  /** The summary service is chosen where it is asked for; without a way to save
   * the choice, in Settings. */
  const setUpSummary = (itemId?: string) =>
    onPersistSettings ? setSetup({ itemId }) : onFix?.("summary");

  const fix = (target: FixTarget) => (target === "summary" ? setUpSummary() : onFix?.(target));

  /** The consent is the last step of the setup; the summary asked for follows. */
  async function finishSetup(next: AppSettings) {
    const itemId = setup?.itemId;
    setSetup(null);
    await onPersistSettings?.(next);
    const item = queue.getSnapshot().items.find((it) => it.id === itemId);
    // Without a record, what is listed; with nothing listed, a video: the most
    // that could go is what is asked about.
    const sources = item
      ? [item.source]
      : scopeListed.length > 0
        ? scopeListed.map((it) => it.source)
        : ["video.mp4"];
    const speechStays = item ? item.madeBy === "local" : recognisedHere(scopeListed, next);
    const refusal = item ? ("text" as const) : ("later" as const);
    const ask = { summary: true, only: "summary" as const, speechStays, refusal };
    if (!(await consent.ensure(next, sources, ask))) return;
    if (item) await queue.makeSummary(item.id, next);
  }

  /** A stopped record is resumed by the start itself, once that is agreed. */
  function continueRecord(itemId: string) {
    void oncePressed((release) => startQueue([itemId], release));
  }

  /** Why Start or Clear all was refused. */
  function refusalText(reason: Extract<Outcome, { ok: false }>["reason"]) {
    switch (reason) {
      case "running":
        return t("msg.queue_already_running");
      case "nothingToRun":
        return t("msg.nothing_to_run");
      case "notAllowed":
        return t("error.output_dir_required");
      case "notLoaded":
        return t("refusal.not_loaded");
      default:
        return t("refusal.busy");
    }
  }

  function forgetProgress(ids: string[]) {
    setItemProgress((prev) => {
      const next = { ...prev };
      for (const id of ids) delete next[id];
      return next;
    });
  }

  function clearDone() {
    const droppedIds = queue
      .getSnapshot()
      .items.filter((j) => j.transcribe.status === "done")
      .map((j) => j.id);
    queue.clearDone();
    forgetProgress(droppedIds);
    api.remove(api.shown.filter((e) => e.view.status === "done").map((e) => e.view.id));
    setChoice(null);
    appendLog(t("msg.cleared_done"));
  }

  async function clearAll() {
    setConfirmingClear(false);
    // A running queue is stopped first: the button works at once, not only after Stop all.
    if (queue.getSnapshot().running) {
      queue.stop("all");
      for (let waited = 0; queue.getSnapshot().running && waited < 20000; waited += 100) {
        await new Promise((resolve) => setTimeout(resolve, 100));
      }
    }
    const outcome = await queue.clearAll({ confirmed: true });
    if (!outcome.ok) {
      appendLog(t("msg.clear_all_refused", { reason: refusalText(outcome.reason) }));
      return;
    }
    // A job of the API that is still going belongs to its client: it stays.
    api.remove(api.shown.filter((e) => !api.isActive(e.view.id)).map((e) => e.view.id));
    setItemProgress({});
    setChoice(null);
    setExistingIds([]);
    appendLog(t("msg.cleared_all"));
  }

  async function removeRecord(item: QueueItem) {
    setRetryError(null);
    const index = records.findIndex((it) => it.id === item.id);
    const neighbour = records[index + 1] ?? records[index - 1];
    if (item.api) {
      api.remove([item.id]);
      setChoice((current) => (current === item.id ? (neighbour?.id ?? "new") : current));
      return;
    }
    const outcome = await queue.remove(item.id);
    if (!outcome.ok) {
      if (outcome.reason === "releaseFailed") setRetryError(item);
      return;
    }
    forgetProgress([item.id]);
    const next = item.groupId ? jobKey(item.groupId) : (neighbour?.id ?? null);
    setChoice((current) => (current === item.id ? next : current));
  }

  async function revealTranscriptInFolder(path: string) {
    try {
      const { revealItemInDir } = await import("@tauri-apps/plugin-opener");
      await revealItemInDir(path);
    } catch (e) {
      const msg = e instanceof Error ? e.message : String(e);
      appendLog(t("error.open_folder", { message: msg }));
    }
  }

  async function openTranscriptFile(path: string) {
    try {
      // Opened by the app itself: only a result document, never a program (card 63).
      const { invoke } = await import("@tauri-apps/api/core");
      await invoke("open_result_file", { path });
    } catch (e) {
      const msg = e instanceof Error ? e.message : String(e);
      appendLog(t("error.open_file", { message: msg }));
    }
  }

  const openSubtaskLink = useCallback(
    async (url: string) => {
      try {
        const { openUrl } = await import("@tauri-apps/plugin-opener");
        await openUrl(url);
      } catch (e) {
        const msg = e instanceof Error ? e.message : String(e);
        appendLog(t("error.open_link", { message: msg }));
      }
    },
    [appendLog, t],
  );

  async function retryStage(item: QueueItem) {
    setRetryError(null);
    const stage = item.acquire.status === "done" ? "transcribe" : "acquire";
    const outcome = await queue.retry(item.id, stage);
    if (outcome.ok) appendLog(t("msg.retry_enqueued", { title: item.displayLabel }));
    // The other refusals have no button to press: Retry is disabled then.
    else if (outcome.reason === "releaseFailed") setRetryError(item);
  }

  /** "Make the summary" of a finished record, the first time or again. */
  function makeSummaryForItem(item: QueueItem) {
    if (!briefServiceReady(settings)) {
      setUpSummary(item.id);
      return;
    }
    const ask = {
      summary: true,
      only: "summary" as const,
      speechStays: item.madeBy === "local",
      refusal: "text" as const,
    };
    void consent.ensure(settings, [item.source], ask).then((allowed) => {
      if (allowed) void queue.makeSummary(item.id, settings);
    });
  }

  function redoRecord(itemId: string) {
    if (!queue.redo(itemId).ok) return;
    setExistingIds((ids) => ids.filter((id) => id !== itemId));
    setChoice(itemId);
  }

  /** The language heard was wrong: the record is made again in this one, now (card 135). */
  function redoRecordIn(itemId: string, language: string) {
    void oncePressed((release) =>
      startQueue([itemId], release, {
        takes: (item) => item.transcribe.status === "done" && canDownload(item),
        apply: (id) => {
          if (!queue.redo(id, language).ok) return;
          setExistingIds((ids) => ids.filter((other) => other !== id));
          setChoice(id);
        },
      }),
    );
  }

  // Progress in percent is on the record itself (decision 58): the log has no such lines.
  const visibleLogLines = useMemo(
    () => logLines.filter((l) => !YT_DLP_PERCENT_LINE_RE.test(l)),
    [logLines],
  );

  const draft = useMemo(() => readLinks(urlDraft), [urlDraft]);
  const pendingUrlCount = draft.links.length;
  const draftPlaylists = draft.links.map(playlistKind);

  const failedUrlItems = useMemo(
    () =>
      items.filter(
        (it) => it.acquire.status === "error" && it.kind === "url",
      ),
    [items],
  );
  const failedUrlCount = failedUrlItems.length;

  const unsupportedUrlItems = useMemo(
    () =>
      items.filter(
        (it) => it.acquire.status === "unsupported" && it.kind === "url",
      ),
    [items],
  );

  const saveBrokenLinks = useCallback(async () => {
    const outDir = settings.outputDir?.trim();
    if (!outDir) {
      appendLog(t("error.output_dir_required"));
      return;
    }
    if (failedUrlItems.length === 0) return;

    // Keep order as in the queue; backend will de-dupe and normalize.
    const failedUrls = failedUrlItems.map((j) => j.source);
    const unsupportedUrls = unsupportedUrlItems.map((j) => j.source);

    // A path of macOS or Linux has no backslash to join with.
    const linksFilePath = outDir.startsWith("/")
      ? `${outDir.replace(/\/+$/, "")}/broken_links.txt`
      : joinPaths(outDir, "broken_links.txt");

    appendLog(t("msg.broken_links_saving", { file: linksFilePath }));
    const savedCount = await saveFailedLinks({
      linksFilePath,
      failedUrls,
      unsupportedUrls,
      copyToDir: outDir,
    });
    const n = typeof savedCount === "number" ? savedCount : 0;
    appendLog(t("msg.broken_links_saved", { count: n, file: linksFilePath }));
    setBrokenSaved({ file: linksFilePath, count: savedCount });
  }, [
    appendLog,
    failedUrlItems,
    settings.outputDir,
    t,
    unsupportedUrlItems,
  ]);

  // What to save is one object, read the same way by Settings (card 202).
  const toSave = saveChoiceOf(settings);
  // The text is always saved (owner decision № 26); Settings says so.
  const toggleSaveSwitch = useCallback(
    (id: SaveSwitch) => {
      if (!onPersistSettings) return;
      const change = { [id]: !toSave[id] };
      // Without WebVTT there are no speaker labels to put into it.
      const next = withSaveChoice(settings, change);
      void onPersistSettings(id === "vtt" && toSave.vtt ? { ...next, labelSpeakers: false } : next);
    },
    [onPersistSettings, settings, toSave],
  );

  const outputFolderLabel = shortOutputFolder(
    settings.outputDir,
    t("steps.result.not_set"),
  );

  const languageSelect = (
    <label className="quick-language">
      <span>{t("language.label")}</span>
      <select
        data-testid="batch-language-select"
        aria-label={t("language.label")}
        value={batchLanguage ?? ""}
        onChange={(event) => chooseLanguage(event.target.value || null)}
      >
        {SPEECH_LANGUAGE_OPTIONS.map(({ value, key, defaultLabel }) => (
          <option key={value || "auto"} value={value}>
            {t(`language.options.${key}`, { defaultValue: defaultLabel })}
          </option>
        ))}
      </select>
    </label>
  );

  // ── What the screen shows ──────────────────────────────────────────────────
  // The add screen until a record of the feed is chosen.
  const entries = feedEntries(records);
  const chosenJob = entries.flatMap((e) => ("job" in e && e.key === choice ? [e.job] : []))[0];
  // A job that shrank to one record is that record.
  const selected = records.find(
    (it) => it.id === choice || (!chosenJob && it.groupId && choice === jobKey(it.groupId)),
  );
  // A record of a job is started from its job or its own screen, also when it is
  // the last one of that job.
  const loose = items.filter((it) => !it.groupId);
  /** The job on the screen, or the one of the record on it. */
  const scopeJob =
    chosenJob ??
    entries.flatMap((e) =>
      "job" in e && e.job.records.some((it) => it.id === selected?.id) ? [e.job] : [],
    )[0];
  /** Under the record of a job the button takes that record alone. */
  const own = selected?.groupId ? selected : undefined;
  const onAdd = !selected && !chosenJob;
  // Card 219: what a press downloads before it starts. Nothing when the run also lacks
  // something no download brings: that is said first.
  const takesLink =
    (onAdd && pendingUrlCount > 0) ||
    (own ? [own] : (chosenJob?.records ?? loose)).some(
      (it) => it.kind === "url" && takeable(it, true),
    );
  const toFetch =
    components && !lackBesidesDownloads(settings)
      ? runDownloads(
          components.components,
          components.models,
          settings,
          isProbablyWindows(),
          { links: takesLink, found: deps },
          queueRunning,
        )
      : [];
  /** Links can be taken: the download of what fetches them comes first. */
  const linksOk = ytDlpAvailable || toFetch.some((n) => n.id === "yt-dlp");
  const startsNow = (it: QueueItem) =>
    hasPendingWork(it) && (linksOk || it.kind !== "url" || it.acquire.status === "done");
  /** What the button takes where it does not speak for the records of no job. */
  const jobTake = own
    ? [own].filter(startsNow)
    : chosenJob?.records.filter((it) => takeable(it, linksOk) && !unticked.has(it.id));
  const waits = (it: QueueItem) =>
    hasPendingWork(it) && !(queueRunning && it.acquire.status === "done");
  /** Added and not started: the list of the add screen. */
  const listed = loose.filter(waits);
  /** The same for the records the screen speaks for. */
  const scopeListed = scopeJob ? scopeJob.records.filter(waits) : own ? [own].filter(waits) : listed;
  /** Of those, the ones the button on the screen speaks for. */
  const startListed = own ? [own].filter(waits) : scopeListed;
  const startable = jobTake ? jobTake.length > 0 : loose.some(startsNow);
  // Links are all there is, and nothing can download them.
  const linksNeeded =
    !startable &&
    (chosenJob
      ? // A job has no field of links: what waits, stopped or failed needs the download.
        chosenJob.records.some((it) => it.kind === "url" && it.acquire.status !== "done")
      : pendingUrlCount > 0 || startListed.some((it) => it.kind === "url"));
  // What the action still needs comes from `setupNeed` alone (card 205).
  const notReady: Blocker | null = setupNeedFrom(
    { source: linksNeeded ? "link" : "file" },
    { lack: readinessComplete ? null : (blocker ?? "setup"), ytDlpFound: ytDlpAvailable },
  );
  const somethingToTake = startable || (onAdd && pendingUrlCount > 0);
  const startDisabled =
    queueRunning || queueLoad.status === "loading" || busyItemIds.size > 0 || !somethingToTake;

  /** The downloads of a press bring what is lacking, or add to what is there. */
  const brings = (...ids: string[]) => toFetch.some((n) => ids.includes(n.id) || ids.includes(n.kind));
  const fetching = fetcher.list !== null;
  /** A download started elsewhere is not joined: it is said as before. */
  const fetchElsewhere =
    !fetching && toFetch.some((n) => components?.running[keyOf(n.kind, n.id)] === "download");
  const fetchFirst =
    toFetch.length > 0 &&
    !fetchElsewhere &&
    (!notReady ||
      (notReady === "ffmpeg" && brings("ffmpeg")) ||
      (notReady === "ytdlp" && brings("yt-dlp")) ||
      (notReady === "whisper" && brings("whisper-cli", "model")));
  /** What is said to be lacking: not what the press itself brings. What no download brings
   * is said first. */
  const lack =
    fetching || fetchFirst ? null : notReady && (lackBesidesDownloads(settings) ?? notReady);
  const fetchProblem = toFetch.flatMap((n) => components?.problems[keyOf(n.kind, n.id)] ?? [])[0];
  /** `button`: the start button that stands under the note. */
  const downloadNote = (button: string) =>
    components && (fetching || fetchFirst) ? (
      <DownloadNote
        list={fetcher.list ?? toFetch}
        running={fetching}
        store={components}
        button={button}
        problem={fetchProblem}
        onCancel={fetcher.cancel}
        onOpenComponents={onFix ? () => onFix("whisper") : undefined}
      />
    ) : null;

  /** "Get text": what is lacking is downloaded first, and the run follows by itself. */
  async function pressGetText() {
    if (!fetchFirst) return getText();
    let ids: string[] = [];
    await oncePressed(async () => {
      const added = onAdd ? await addUrlsFromDraft() : [];
      const listedNow = queue
        .getSnapshot()
        .items.filter((it) => !it.groupId && startsNow(it))
        .map((it) => it.id);
      ids = jobTake?.map((it) => it.id) ?? [...new Set([...listedNow, ...added])];
    });
    if (ids.length > 0) await fetcher.start(toFetch, { ids, job: false });
  }
  const pressJobStart = (ids: string[]) =>
    fetchFirst ? void fetcher.start(toFetch, { ids, job: true }) : void startJob(ids);

  useEffect(() => {
    const asked = fetcher.ready;
    if (!asked) return;
    fetcher.taken();
    // Something is still lacking: it is said, and nothing starts.
    if (!notReady) void (asked.job ? startJob(asked.ids) : getText(asked.ids));
  });

  // One main action on the screen.
  const selectedStatus = selected && itemStatus(selected);
  // A finished or stopped record has its own way on: no run of the queue there.
  const ownWayOn = selectedStatus === "done" || selectedStatus === "cancelled";
  // A failed record has "Retry" of its own. The queue's Start would only take other records
  // that wait, so it is not shown here (card 101 item 3) unless something is lacking.
  const failedAlone =
    selectedStatus === "error" && selected !== undefined && !canStart(selected) && !queueRunning;
  const startIsPrimary = selected ? !ownWayOn && !failedAlone && (startable || queueRunning) : true;
  const recordPrimary: RecordPrimary = !selected
    ? null
    : selectedStatus === "cancelled"
      ? "continue"
      : startIsPrimary
        ? null
        : selectedStatus === "error"
          ? "retry"
          : "open";

  const percents: Record<string, number | undefined> = {};
  for (const it of records) {
    if (it.acquire.status === "running" || it.transcribe.status === "running") {
      percents[it.id] = processingOf(it, progressOf(it, snapshotOf(it.id), false), false)?.percent;
    }
  }

  const existing = items.filter((it) => existingIds.includes(it.id));

  const working = queueRunning || busyItemIds.size > 0;
  useEffect(() => onBusyChange?.(working), [working, onBusyChange]);

  const startAsked = useRef(0);
  useEffect(() => {
    if (startRequest === startAsked.current || queueLoad.status !== "ready") return;
    // Taken once: a request that cannot be met now never starts the queue later by itself.
    startAsked.current = startRequest;
    // Nothing to take, or something still missing: the person stays on the screen.
    if (!notReady && !startDisabled) void getText();
  });

  const choose = (id: string) => {
    frame?.onChosen();
    setJobFocus(null);
    setChoice(id);
    setSheetOpen(false);
    if (id === "new") setDroppedBehind(0);
  };

  // The greeting is for whoever never had a record; an emptied feed is not that.
  const [hadRecords, setHadRecords] = useState(
    () => localStorage.getItem(HAD_RECORDS) === "1",
  );
  useEffect(() => {
    if (records.length === 0 || hadRecords) return;
    localStorage.setItem(HAD_RECORDS, "1");
    setHadRecords(true);
  }, [hadRecords, records.length]);
  const used = hadRecords || settings.onboardingCompleted === true;
  const title =
    records.length > 0 || queueLoad.status !== "ready"
      ? t("workspace.title")
      : tShell(used ? "add.title_empty" : "add.title_first");

  // Without a summary service only the text is made, and the button says so.
  const makesSummary =
    (selected?.scenario ?? scenario) === "summary" && briefServiceReady(settings);

  // What a press of the button takes: the waiting records and, on the add screen,
  // the links of the field. A channel is not counted, its size is not known yet:
  // the label says that it comes on top.
  const waiting = jobTake ?? loose.filter(startsNow);
  const finishedSources = new Set(
    items.filter((it) => it.transcribe.status === "done").map((it) => it.source),
  );
  const draftLinks =
    !onAdd || !linksOk
      ? []
      : draft.links
          .map((link) =>
            playlistKind(link) === "videoInList" && !wholePlaylist ? oneVideo(link) : link,
          )
          .filter((link) => !isUnsupportedMediaUrl(link) && !finishedSources.has(link));
  const channels = draftLinks.filter(isCastboxChannelUrl).length;
  const startCount = waiting.length + draftLinks.length - channels;
  const startSources = [...waiting.map((it) => it.source), ...draftLinks];
  const summaryReady = briefServiceReady(settings);
  const startSummarises =
    summaryReady &&
    (waiting.some((it) => it.scenario === "summary") ||
      (draftLinks.length > 0 && scenario === "summary"));
  const startLines = sendLines(
    settings,
    startSources.length > 0 ? startSources : startListed.map((it) => it.source),
    startSources.length > 0 ? startSummarises : summaryReady && scenario === "summary",
  );
  // Two words for one record, a number only for a batch.
  const wordsOf = startSummarises || makesSummary ? "summary" : "text";
  const counted = () =>
    tShell(startSummarises ? "add.start_summaries" : "add.start_texts", { n: startCount });
  const one = () => (wordsOf === "summary" ? tShell("add.start_summary") : t("btn.start"));
  const startLabel =
    !queueRunning && channels > 0 && startCount > 0
      ? tShell("batch.with_channel", { start: startCount > 1 ? counted() : one() })
      : !queueRunning && startCount > 1
        ? counted()
        : one();

  const mismatch = speechMismatch(startListed);
  const mismatchWarning = mismatch ? (
    <div className="language-mismatch" role="status" data-testid="language-mismatch">
      <p>
        {tShell("batch.mismatch", {
          language: t(`language.options.${mismatch.language}`, {
            defaultValue: mismatch.language,
          }),
        })}
      </p>
      <button type="button" onClick={() => detectFor(mismatch.records)}>
        {tShell("batch.detect")}
      </button>
    </div>
  ) : null;

  // The record screen: its language for every record that waits.
  const languageForAll =
    selected &&
    scopeListed.some((it) => it.id === selected.id) &&
    scopeListed.some((it) => it.language !== selected.language)
      ? {
          count: scopeListed.length,
          apply: () =>
            scopeJob
              ? setLanguages(scopeListed.map((it) => it.id), selected.language)
              : chooseLanguage(selected.language),
        }
      : undefined;

  const mainButton = lack ? (
    <SetupLine what={lack} onFix={onFix} downloads={components} />
  ) : (
    <>
      {downloadNote(startLabel)}
      {fetching ? null : (
        <button
          type="button"
          className={startIsPrimary ? "primary motion-button--start" : "motion-button--start"}
          data-testid="start-queue"
          disabled={startDisabled}
          onClick={() => void pressGetText()}
        >
          {startLabel}
        </button>
      )}
    </>
  );

  // A record the run holds has "Stop" on itself: no dead Start under it. And
  // no pale Start with nothing to start; what is lacking is still said.
  const barButton = selected?.api
    ? null
    : fetching && selected
    ? mainButton
    : chosenJob ||
    !selected ||
    ownWayOn ||
    // Nor on a failed one while a run goes on: its way on is "Retry", after the run.
    (queueRunning && selectedStatus === "error") ||
    runItemIds.has(selected.id) ||
    (!lack && (!somethingToTake || failedAlone))
      ? null
      : mainButton;

  // What goes where stays with the button: pinned or not, they are read together.
  const actionsRow = (
    <div className={lack ? "source-composer-actions" : "source-composer-actions is-pinned"}>
      {selected ? null : mismatchWarning}
      <SendLines lines={startLines} />
      {!selected && !lack && !somethingToTake && !queueRunning ? (
        <p className="add-hint">{tShell("add.nothing_yet")}</p>
      ) : null}
      {languageSelect}
      {pendingUrlCount > 0 ? (
        <button type="button" data-testid="add-urls" onClick={() => void addToList()}>
          {t("btn.add_urls")}
        </button>
      ) : null}
      {selected ? null : mainButton}
    </div>
  );

  const existingNotices =
    existing.length > 1 ? (
      <div className="exists-notice" role="status">
        <p>{tShell("exists.many", { count: existing.length })}</p>
      </div>
    ) : (
      existing.map((it) => (
        <div className="exists-notice" role="status" key={it.id}>
          <p>{tShell("exists.body", { title: recordTitle(it) })}</p>
          <button type="button" onClick={() => choose(it.id)}>
            {tShell("exists.open")}
          </button>
          <button type="button" disabled={queueRunning} onClick={() => redoRecord(it.id)}>
            {tShell("exists.redo")}
          </button>
        </div>
      ))
    );

  return (
    <section
      className="queue-panel shell"
      aria-label={t("panel_aria")}
      data-testid="queue-panel"
      data-queue-running={queueRunning ? "true" : "false"}
    >
      {batch.dialog}
      {consent.dialog}
      {setup ? (
        <LazyBoundary>
          <ServiceSetup
            settings={settings}
            onDone={(next) => void finishSetup(next)}
            onClose={() => setSetup(null)}
          />
        </LazyBoundary>
      ) : null}
      {dragging ? <DropOverlay /> : null}
      {confirmingClear ? (
        <Modal
          title={tShell("clear.title")}
          confirm={tShell("clear.confirm")}
          cancel={tShell("clear.cancel")}
          onConfirm={() => void clearAll()}
          onCancel={() => setConfirmingClear(false)}
        >
          <p>{tShell(queueRunning ? "clear.bodyRunning" : "clear.body")}</p>
        </Modal>
      ) : null}
      {closeAsked > 0 ? (
        <Modal
          title={tShell("close.title")}
          confirm={tShell("close.confirm")}
          cancel={tShell("close.cancel")}
          onConfirm={() => void stopAndClose()}
          onCancel={stay}
        >
          <p>{tShell("close.body")}</p>
        </Modal>
      ) : null}

      <div className="shell-topbar">
        <button
          type="button"
          data-testid="open-records"
          aria-expanded={sheetOpen}
          aria-controls="record-feed"
          onClick={() => setSheetOpen(true)}
        >
          {tShell("feed.label")}
          {records.length > 0 ? ` · ${records.length}` : ""}
        </button>
        <button type="button" onClick={() => choose("new")}>
          <span aria-hidden="true">+ </span>
          {tShell("feed.new")}
        </button>
      </div>

      <RecordFeed
        items={records}
        queueNote={
          apiQueue.running + apiQueue.waiting > 0 ? (
            <p className="feed-api-queue" data-testid="api-queue" role="status">
              {tShell("api.queue", apiQueue)}
            </p>
          ) : null
        }
        selectedId={chosenJob ? jobKey(chosenJob.id) : (selected?.id ?? null)}
        percents={percents}
        onSelect={choose}
        onNew={() => choose("new")}
        onChooseFile={() => {
          choose("new");
          void addFilesViaDialog();
        }}
        open={sheetOpen}
        onClose={() => setSheetOpen(false)}
        onReveal={(path) => void revealTranscriptInFolder(path)}
        onRemove={(item) => void removeRecord(item)}
        stamps={settings.copyWithTimestamps}
        onClearDone={clearDone}
        onClearAll={() => setConfirmingClear(true)}
        hasFinished={records.some((it) => ["done", "error", "cancelled"].includes(itemStatus(it)))}
        clearBusy={briefRetries.size > 0}
        brand={frame?.brand}
        nav={frame?.nav}
        host={frame?.host}
      />

      <div className="shell-main">
        {queueLoadError !== null ? (
          <QueueLoadError
            details={queueLoadError}
            retrying={queueLoad.status === "loading"}
            retryDisabled={queueRunning}
            onRetry={() => void queue.load()}
          />
        ) : null}

        {closeFailed ? (
          <div className="settings-alert settings-alert--error" role="alert">
            <p>{tShell("close.failed")}</p>
          </div>
        ) : null}

        {retryError && items.some((it) => it.id === retryError.id) ? (
          <div
            className="settings-alert settings-alert--error"
            role="alert"
            data-testid="queue-retry-error"
          >
            <p>{t("error.release_failed", { title: retryError.displayLabel })}</p>
          </div>
        ) : null}

        {(selected || chosenJob) && droppedBehind > 0 ? (
          <div className="exists-notice" role="status">
            <p>{tShell("add.dropped", { count: droppedBehind })}</p>
            <button type="button" onClick={() => choose("new")}>
              {tShell("add.show_dropped")}
            </button>
          </div>
        ) : null}

        {/* The add screen stays mounted: what was typed is not lost. */}
        <div className="add-screen" hidden={selected !== undefined || chosenJob !== undefined}>
          <header className="queue-intro">
            {records.length === 0 ? <Wave /> : null}
            <h2>{title}</h2>
          </header>

          {chosenJob ? null : existingNotices}

          <ScenarioSwitch
            value={scenario}
            onChange={chooseScenario}
            summaryStays={
              settings.briefProvider === "openaiCompatible" &&
              isLocalAddress(settings.briefBaseUrl)
            }
          />

          <section className="source-composer">
            {scenario === "summary" && !briefServiceReady(settings) ? (
              <SetupLine what="summary" onFix={fix} />
            ) : null}

            <label className="field url-field">
              <span>{tShell("add.link")}</span>
              <textarea
                data-testid="url-input"
                value={urlDraft}
                onChange={(e) => setUrlDraft(e.target.value)}
                rows={2}
                placeholder={t("url_field.placeholder")}
              />
            </label>
            {!used && records.length === 0 && queueLoad.status === "ready" ? (
              <ExampleCards scenario={scenario} />
            ) : null}

            {draft.notLinks.length > 0 || draft.unsupported.length > 0 ? (
              <div className="link-problems" role="status" data-testid="link-problems">
                {draft.notLinks.length > 0 ? (
                  <p>{tShell("add.not_links", { names: draft.notLinks.join(", ") })}</p>
                ) : null}
                {draft.unsupported.length > 0 ? (
                  <p>{tShell("add.unsupported", { names: draft.unsupported.join(", ") })}</p>
                ) : null}
              </div>
            ) : null}
            {draftPlaylists.includes("videoInList") ? (
              <div className="playlist-offer">
                <p>{tShell("add.playlist.one")}</p>
                <label>
                  <input
                    type="checkbox"
                    checked={wholePlaylist}
                    onChange={(e) => setWholePlaylist(e.target.checked)}
                  />
                  <span>{tShell("add.playlist.whole")}</span>
                </label>
              </div>
            ) : null}
            {draftPlaylists.includes("wholeList") ? (
              <p className="playlist-offer">{tShell("add.playlist.list")}</p>
            ) : null}

            <div
              className="drop-zone"
              data-testid="drop-zone"
              onDragOver={(e) => {
                e.preventDefault();
                e.stopPropagation();
              }}
            >
              <p>
                <strong>{tShell("add.drop_title")}</strong>
                <span className="drop-hint">{tShell("add.drop_hint")}</span>
              </p>
              {/* One control of two parts: the system has no dialog for both. */}
              <div className="queue-toolbar choose-files" role="group" aria-labelledby="choose-files">
                <span id="choose-files">{tShell("add.choose")}</span>
                <button
                  type="button"
                  aria-label={t("btn.add_files")}
                  onClick={() => void addFilesViaDialog()}
                >
                  {tShell("add.choose_part_files")}
                </button>
                <button
                  type="button"
                  aria-label={t("btn.add_folder")}
                  onClick={() => void addFolder()}
                >
                  {tShell("add.choose_part_folder")}
                </button>
              </div>
            </div>

            {skipped && !chosenJob ? <SkippedNotice report={skipped} /> : null}

            <AddedList items={listed} onRemove={(item) => void removeRecord(item)} />

            {lack ? actionsRow : null}

            {scenario === "summary" ? (
              <div className="summary-input">
                <button
                  type="button"
                  disabled={!briefServiceReady(settings) || fileSummary?.state === "running"}
                  onClick={() => void summariseFile()}
                >
                  {tShell("add.from_transcript")}
                </button>
                {fileSummary ? (
                  <div role="status" data-testid="file-summary">
                    {fileSummary.state === "running" ? (
                      <p>{tShell("add.summary_running")}</p>
                    ) : fileSummary.state === "failed" ? (
                      <p>{fileSummary.text}</p>
                    ) : (
                      <>
                        <p>
                          {tShell("add.summary_saved")}{" "}
                          <span className="record-path">{plainPath(fileSummary.path)}</span>
                        </p>
                        <button type="button" onClick={() => void openTranscriptFile(fileSummary.path)}>
                          {t("actions.open_file")}
                        </button>
                      </>
                    )}
                  </div>
                ) : null}
              </div>
            ) : null}
          </section>

          <div className="batch-profile-bar" data-testid="batch-profile-bar">
            <strong className="batch-profile-label">{t("profile.title")}</strong>
            <div className="batch-profile-facts">
              <div className="batch-profile-fact">
                <span>{t("profile.save_to")}</span>
                <strong title={settings.outputDir ?? undefined}>
                  {outputFolderLabel}
                </strong>
              </div>
              <div className="batch-profile-fact batch-profile-fact--formats">
                <SaveMenu choice={toSave} disabled={!onPersistSettings} onToggle={toggleSaveSwitch} />
              </div>
            </div>
            {onOpenOutputSettings ? (
              <button
                type="button"
                className="profile-change-button"
                onClick={onOpenOutputSettings}
              >
                {t("profile.change")}
              </button>
            ) : null}
          </div>

          {/* The pinned row is the end of the screen, so it stands in one place
              whether the screen is empty or filled. */}
          {lack ? null : actionsRow}
        </div>

        {selected && scopeJob ? (
          <button
            // Not the key of the record view beside it.
            key={`back:${selected.id}`}
            type="button"
            className="job-back"
            autoFocus={jobFocus?.to === "record" && jobFocus.id === selected.id}
            onClick={() => {
              choose(jobKey(scopeJob.id));
              setJobFocus({ to: "row", id: selected.id });
            }}
          >
            <span aria-hidden="true">← </span>
            {tShell("job.back", {
              title: scopeJob.title || tShell("job.files", { count: scopeJob.records.length }),
            })}
          </button>
        ) : null}

        {chosenJob ? (
          <LazyBoundary>
            <JobScreen
              key={chosenJob.id}
              job={chosenJob}
              settings={settings}
              ytDlpAvailable={linksOk}
              unticked={unticked}
              onTick={tickRecords}
              filter={jobFilters[chosenJob.id] ?? NO_FILTER}
              onFilter={(next) => setJobFilters((all) => ({ ...all, [chosenJob.id]: next }))}
              onScenario={(ids, next) => queue.setScenario(ids, next)}
              onLanguage={setLanguages}
              onStart={pressJobStart}
              running={chosenJob.records.some(
                (it) => runItemIds.has(it.id) || briefRetries.has(it.id) || api.isActive(it.id),
              )}
              percents={percents}
              onStop={(ids) => {
                queue.stopItems(ids);
                api.stop(ids);
                appendLog(t("msg.stop_requested"));
              }}
              onRetryFailed={(ids) => void retryFailed(ids)}
              onReveal={(path) => void revealTranscriptInFolder(path)}
              onRemove={(ids) => void removeJob(chosenJob.id, ids)}
              busy={queueRunning || queueLoad.status === "loading" || busyItemIds.size > 0}
              blocker={lack}
              download={downloadNote}
              downloading={fetching}
              onFix={fix}
              onOpen={(id) => {
                choose(id);
                setJobFocus({ to: "record", id });
              }}
              focusId={jobFocus?.to === "row" ? jobFocus.id : undefined}
              notices={
                  addedJob === chosenJob.id ? (
                    <>
                      {existingNotices}
                      {skipped ? <SkippedNotice report={skipped} /> : null}
                    </>
                  ) : null
                }
              />
          </LazyBoundary>
        ) : null}

        {selected ? (
          <RecordView
            key={selected.id}
            item={selected}
            progress={progressOf(selected, snapshotOf(selected.id), briefRetries.has(selected.id))}
            primary={recordPrimary}
            retryDisabled={queueRunning || busyItemIds.has(selected.id)}
            continueDisabled={
              !readinessComplete || queueRunning || busyItemIds.has(selected.id)
            }
            briefRunning={briefRetries.has(selected.id)}
            showBrief={selected.scenario === "summary" || briefServiceReady(settings)}
            inRun={runItemIds.has(selected.id) || api.isActive(selected.id)}
            signIn={settings}
            settings={settings}
            onSwitchLocal={onOpenEngineSettings}
            onSwitchToGroq={onSwitchToGroq}
            onOpenSetting={onOpenSetting}
            components={components}
            onStop={() => {
              if (selected.api) api.stop([selected.id]);
              else queue.stopItem(selected.id);
              appendLog(t("msg.stop_requested"));
            }}
            // Only the two sign-in fields change; nothing is downloaded again by itself.
            onUseFirefox={(fields) => void onPersistSettings?.({ ...settings, ...fields })}
            onContinue={() => continueRecord(selected.id)}
            onRetry={() => void retryStage(selected)}
            onRedo={() => redoRecord(selected.id)}
            onRemove={() => void removeRecord(selected)}
            onOpenFile={(path) => void openTranscriptFile(path)}
            onReveal={(path) => void revealTranscriptInFolder(path)}
            onBrief={() => makeSummaryForItem(selected)}
            onCancelBrief={() => queue.cancelBrief(selected.id)}
            onSetUpSummary={
              onPersistSettings || onFix ? () => setUpSummary(selected.id) : undefined
            }
            onLanguageChange={changeItemLanguage}
            languageForAll={languageForAll}
            onRedoInLanguage={
              selected.api ? undefined : (language) => redoRecordIn(selected.id, language)
            }
            onOpenSubtaskLink={openSubtaskLink}
            gpuFallback={gpuFellBack.has(selected.id)}
            onFix={onFix}
            onSetUpService={
              onPersistSettings || onFix ? () => setUpSummary(selected.id) : undefined
            }
            onChooseFolder={onOpenOutputSettings}
            onAddAgain={() => choose("new")}
            onNoSpeech={() => queue.applyBackendEvent({ type: "noSpeech", jobId: selected.id })}
          />
        ) : null}

        {failedUrlCount > 0 ? (
          <details
            className="broken-links-save"
            hidden={selected !== undefined || chosenJob !== undefined}
          >
            <summary>{tShell("add.advanced")}</summary>
            <p className="hint">{t("broken_links.where")}</p>
            <button
              type="button"
              data-testid="save-broken-links"
              onClick={() => void saveBrokenLinks()}
            >
              {t("btn.save_broken_links")}
            </button>
            {brokenSaved ? (
              <div data-testid="broken-links-result">
                <p className="hint" role="status">
                  {brokenSaved.count === null
                    ? t("broken_links.failed", { file: brokenSaved.file })
                    : t("broken_links.saved", { file: brokenSaved.file })}
                </p>
                {brokenSaved.count === null ? null : (
                  <button
                    type="button"
                    onClick={() => void revealTranscriptInFolder(brokenSaved.file)}
                  >
                    {t("broken_links.show_in_folder")}
                  </button>
                )}
              </div>
            ) : null}
          </details>
        ) : null}

        {/* The way on of a record stays in sight. With only "More" in it the
            bar is not pinned: it would lie over the videos of a playlist. Nor on
            a failed record: its way on is "Retry", in the record itself. */}
        <div
          className={
            barButton && selectedStatus !== "error"
              ? "queue-run-row batch-bar batch-bar--pinned"
              : "queue-run-row batch-bar"
          }
          // A job has its own start and stop on its screen.
          hidden={chosenJob !== undefined || (!queueRunning && !barButton)}
        >
          {/* What leaves this computer is read with the button, right above it. */}
          {barButton && !lack ? (
            <>
              {mismatchWarning}
              <SendLines lines={startLines} />
            </>
          ) : null}
          {barButton}

          {/* The three stops stay in sight, only grouped (card 209, decision 4). */}
          {queueRunning ? (
            <div className="stop-group" role="group" aria-label={tShell("processing.stop_group")}>
              <button type="button" data-testid="stop-all" onClick={() => stop("all")}>
                {t("btn.stop_all")}
              </button>
              <button type="button" data-testid="stop-downloads" onClick={() => stop("downloads")}>
                {t("btn.stop_downloads")}
              </button>
              <button
                type="button"
                data-testid="stop-transcription"
                onClick={() => stop("transcription")}
              >
                {t("btn.stop_transcription")}
              </button>
            </div>
          ) : null}
        </div>

        {/* The log is read in Help → Diagnostics (card 204); here it is only kept, out of sight. */}
        <div className="log-panel">
          <pre
            className="log-body sr-only"
            id="queue-log-body"
            data-testid="queue-log"
            aria-hidden="true"
          >
            {visibleLogLines.length === 0 ? t("log.empty") : visibleLogLines.join("\n")}
          </pre>
        </div>
      </div>
    </section>
  );
}
