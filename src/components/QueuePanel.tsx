import { open } from "@tauri-apps/plugin-dialog";
import type { TFunction } from "i18next";
import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";
import {
  estimateOcrBatch,
  openSessionLog,
  resolveCastboxChannel,
  saveFailedLinks,
  expandMediaPaths,
  scanMediaFolder,
  sessionLogAppendUi,
} from "../lib/invokeSafe";
import {
  fileBasenameNoExt,
  isCastboxChannelUrl,
  newJobId,
  parseInputLines,
  shortLabel,
} from "../lib/queueUtils";
import { SPEECH_LANGUAGE_OPTIONS } from "../lib/speechLanguages";
import {
  confirmBriefPrivacy,
  quickToggleBrief,
  quickToggleWebVtt,
} from "../lib/effectiveSettings";
import { reconcileProfileId } from "../lib/profiles";
import { briefServiceReady, isLocalAddress } from "../lib/briefService";
import { createQueue, recordTitle } from "../lib/queueLifecycle/queue";
import { tauriStages, tauriStore } from "../lib/queueLifecycle/tauriAdapter";
import type { NewSource, Outcome, QueueLogEntry } from "../lib/queueLifecycle/types";
import type { JobProgressSnapshot, QueueItem, SubtaskStatus } from "../types/queue";
import { itemStatus } from "../types/queue";
import type { AppSettings, CostEstimate } from "../types/settings";
import { Modal } from "./Modal";
import { QueueLoadError } from "./QueueLoadError";
import { useSendConsent } from "./SendConsent";
import { RecordFeed } from "./shell/RecordFeed";
import { type RecordPrimary, RecordView } from "./shell/RecordView";
import { Wave } from "./shell/StatusMark";

type Props = {
  settings: AppSettings;
  /** Derived in App from deps + output folder + API key */
  readinessComplete: boolean;
  /** False while `settings` are still the defaults, not what was stored. */
  settingsReady?: boolean;
  ytDlpAvailable?: boolean;
  onOpenOutputSettings?: () => void;
  /** Persist quick Defaults toggles (VTT / video / audio) immediately. */
  onPersistSettings?: (next: AppSettings) => void | Promise<void>;
};

const MAX_LOG = 200;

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

function hasPendingWork(item: QueueItem): boolean {
  return (
    item.acquire.status === "pending" ||
    item.acquire.status === "waiting" ||
    (item.acquire.status === "done" && item.transcribe.status === "pending")
  );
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

/** Leftover snapshots of the download phase, not of the transcription. */
const DOWNLOAD_PHASES = new Set(["yt-dlp", "yt-dlp-video", "ffmpeg", "audio-save", "prepare"]);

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

export function QueuePanel({
  settings,
  readinessComplete,
  settingsReady = true,
  ytDlpAvailable = true,
  onOpenOutputSettings,
  onPersistSettings,
}: Props) {
  const { t } = useTranslation("queue");
  const { t: tShell } = useTranslation("shell");
  const consent = useSendConsent();
  const { recursiveFolderScan } = settings;
  const [urlDraft, setUrlDraft] = useState("");
  const [batchLanguage, setBatchLanguage] = useState<string | null>(
    settings.language,
  );
  const [logLines, setLogLines] = useState<string[]>([]);
  const [itemProgress, setItemProgress] = useState<
    Record<string, JobProgressSnapshot>
  >({});
  /** The row whose Retry could not delete its old files. */
  const [retryError, setRetryError] = useState<QueueItem | null>(null);
  const [logVisible, setLogVisible] = useState(false);
  const [showDownloadPercents, setShowDownloadPercents] = useState(false);
  const [ocrEstimate, setOcrEstimate] = useState<CostEstimate | null>(null);
  const [brokenLinksPath, setBrokenLinksPath] = useState("");
  /** The chosen record, "new" for the add screen; null until the user chooses. */
  const [choice, setChoice] = useState<string | null>(null);
  const [sheetOpen, setSheetOpen] = useState(false);
  const [confirmingClear, setConfirmingClear] = useState(false);
  /** Finished records whose source was just added again. */
  const [existingIds, setExistingIds] = useState<string[]>([]);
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
  } = useSyncExternalStore(queue.subscribe, queue.getSnapshot);

  useEffect(() => {
    const IMAGE_DOC_EXTS = new Set([
      "jpg", "jpeg", "png", "gif", "webp", "bmp", "tiff", "tif", "pdf", "docx",
    ]);
    function isVisionSource(src: string) {
      const ext = src.split(".").pop()?.toLowerCase() ?? "";
      return IMAGE_DOC_EXTS.has(ext);
    }
    const ocrSources = items
      .filter((j) => j.acquire.status === "pending" && isVisionSource(j.source))
      .map((j) => j.source);
    if (ocrSources.length === 0 || settings.visionMode !== "gemini") {
      setOcrEstimate(null);
      return;
    }
    estimateOcrBatch(ocrSources).then((est) => setOcrEstimate(est ?? null));
  }, [items, settings.visionMode]);

  const appendLog = useCallback((line: string) => {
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
    queue.applyDefaultScenario(settings.generateBrief ? "summary" : "text");
  }, [queue, queueLoad.status, settings.generateBrief, settingsReady]);

  useEffect(() => {
    setBatchLanguage(settings.language);
  }, [settings.language]);

  const addItems = useCallback(
    (incoming: NewSource[]) => {
      // What was just added is shown on the add screen, ready to start.
      setChoice("new");
      // The global switch is only the default of a new row.
      const scenario = settings.generateBrief ? "summary" : "text";
      const { existing } = queue.add(incoming, batchLanguage, scenario);
      setExistingIds(existing);
    },
    [batchLanguage, queue, settings.generateBrief],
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
          addItems(incoming);
          appendLog(t("msg.added_paths_drop", { count: incoming.length }));
          return;
        }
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
          if (event.payload.type === "drop") {
            onPathsDropped(event.payload.paths);
          }
        }),
      )
      .then((fn) => {
        if (!ac.signal.aborted) unlisten = fn;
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
            t("msg.setting_not_applied", {
              what: t(`not_applied.${field}`, { defaultValue: field }),
              why: t(`not_applied.${reasonCode}`, { defaultValue: reasonCode }),
            }),
          );
          queue.applyBackendEvent({ type: "settingNotApplied", jobId, field, reasonCode });
        });
        return [u1, u2, u3, u4, u5] as const;
      })
      .then((tuple) => {
        if (!ac.signal.aborted && tuple) {
          unlistenProgress = tuple[0];
          unlistenPipeline = tuple[1];
          unlistenPlaylist = tuple[2];
          unlistenSubtask = tuple[3];
          unlistenReason = tuple[4];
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
    };
  }, [appendLog, queue, t]);

  async function addUrlsFromDraft() {
    const lines = parseInputLines(urlDraft);
    if (lines.length === 0) return;

    const toAdd: Array<{
      kind: "url";
      source: string;
      displayLabel: string;
    }> = [];

    for (const source of lines) {
      if (isCastboxChannelUrl(source)) {
        appendLog(t("msg.expanding_castbox", { url: shortLabel(source, 64) }));
        try {
          const ch = await resolveCastboxChannel(source);
          for (const ep of ch.episodes) {
            toAdd.push({
              kind: "url",
              source: ep.url,
              displayLabel: ep.title.trim() || shortLabel(ep.url),
            });
          }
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

    if (toAdd.length === 0) return;
    addItems(toAdd);
    appendLog(t("msg.added_urls", { count: toAdd.length }));
    setUrlDraft("");
  }

  async function addFolder() {
    const dir = await open({ directory: true, multiple: false });
    if (typeof dir !== "string" || !dir.trim()) return;
    appendLog(t("msg.scanning_folder", { path: shortLabel(dir, 80) }));
    const files = await scanMediaFolder(dir.trim(), recursiveFolderScan);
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

  /** Ask for consent where needed, then run every row that can start, or `only`. */
  async function startQueue(only?: string) {
    const current = queue.getSnapshot();
    if (current.running) {
      appendLog(t("msg.queue_already_running"));
      return;
    }
    const pending = current.items.filter((it) => (!only || it.id === only) && canStart(it));
    if (pending.length === 0) {
      appendLog(t("msg.nothing_to_run"));
      return;
    }
    // A model that is not set up is sent nothing: no question about it.
    const summary =
      briefServiceReady(settings) && pending.some((it) => it.scenario === "summary");
    const sources = pending.map((it) => it.source);
    if (!(await consent.ensure(settings, sources, { summary }))) return;
    const run = queue.start(settings, {
      canDownloadUrls: ytDlpAvailable,
      only: only ? [only] : undefined,
    });
    // A refused start never becomes running: nothing began.
    if (queue.getSnapshot().running) {
      appendLog(t("msg.starting_queue", { count: pending.length }));
    }
    const outcome = await run;
    appendLog(
      outcome.ok
        ? t("msg.queue_idle")
        : t("msg.start_refused", { reason: refusalText(outcome.reason) }),
    );
  }

  function continueRecord(itemId: string) {
    if (queue.resume(itemId).ok) void startQueue(itemId);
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
    setChoice(null);
    appendLog(t("msg.cleared_done"));
  }

  async function clearAll() {
    setConfirmingClear(false);
    const outcome = await queue.clearAll({ confirmed: true });
    if (!outcome.ok) {
      appendLog(t("msg.clear_all_refused", { reason: refusalText(outcome.reason) }));
      return;
    }
    setItemProgress({});
    setChoice(null);
    setExistingIds([]);
    appendLog(t("msg.cleared_all"));
  }

  async function removeRecord(item: QueueItem) {
    setRetryError(null);
    const index = items.findIndex((it) => it.id === item.id);
    const neighbour = items[index + 1] ?? items[index - 1];
    const outcome = await queue.remove(item.id);
    if (!outcome.ok) {
      if (outcome.reason === "releaseFailed") setRetryError(item);
      return;
    }
    forgetProgress([item.id]);
    setChoice((current) => (current === item.id ? (neighbour?.id ?? null) : current));
  }

  function copyLog() {
    void navigator.clipboard.writeText(logLines.join("\n"));
    appendLog(t("msg.log_copied"));
  }

  async function openLogFile() {
    const ok = await openSessionLog();
    if (!ok) {
      appendLog(t("msg.session_log_unavailable"));
    }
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
      const { openPath } = await import("@tauri-apps/plugin-opener");
      await openPath(path);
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
    const ask = { summary: briefServiceReady(settings), only: "summary" as const };
    void consent.ensure(settings, [item.source], ask).then((allowed) => {
      if (allowed) void queue.makeSummary(item.id, settings);
    });
  }

  function redoRecord(itemId: string) {
    if (!queue.redo(itemId).ok) return;
    setExistingIds((ids) => ids.filter((id) => id !== itemId));
    setChoice(itemId);
  }

  const visibleLogLines = useMemo(() => {
    if (showDownloadPercents) return logLines;
    return logLines.filter((l) => !YT_DLP_PERCENT_LINE_RE.test(l));
  }, [logLines, showDownloadPercents]);

  const pendingUrlCount = useMemo(
    () =>
      urlDraft
        .split(/\r?\n/)
        .map((line) => line.trim())
        .filter(Boolean).length,
    [urlDraft],
  );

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

    const defaultLinksFile = joinPaths(outDir, "broken_links.txt");
    const linksFilePath = brokenLinksPath.trim() || defaultLinksFile;

    appendLog(t("msg.broken_links_saving", { file: linksFilePath }));
    const savedCount = await saveFailedLinks({
      linksFilePath,
      failedUrls,
      unsupportedUrls,
      copyToDir: outDir,
    });
    const n = typeof savedCount === "number" ? savedCount : 0;
    appendLog(t("msg.broken_links_saved", { count: n, file: linksFilePath }));
  }, [
    appendLog,
    brokenLinksPath,
    failedUrlItems,
    settings.outputDir,
    t,
    unsupportedUrlItems,
  ]);

  const addUrlsLabel =
    pendingUrlCount <= 0
      ? t("btn.add_urls")
      : pendingUrlCount === 1
        ? t("btn.add_item")
        : t("btn.add_items", { count: pendingUrlCount });

  const outputFormatChips = [
    {
      id: "txt",
      label: "TXT",
      kind: "txt" as const,
      pressed: true,
      disabled: true,
      title: t("profile.chip_txt_always"),
    },
    {
      id: "vtt",
      label: "VTT",
      kind: "vtt" as const,
      pressed: settings.exportWebVtt,
      disabled: !onPersistSettings,
      title: t("profile.chip_vtt"),
    },
    {
      id: "video",
      label: "Video",
      kind: "video" as const,
      pressed: settings.keepDownloadedVideo,
      disabled: !onPersistSettings,
      title: t("profile.chip_video"),
    },
    {
      id: "audio",
      label: "Audio",
      kind: "audio" as const,
      pressed: settings.keepDownloadedAudio,
      disabled: !onPersistSettings,
      title: t("profile.chip_audio"),
    },
    {
      id: "info",
      label: "Info",
      kind: "info" as const,
      pressed: settings.keepMediaInfo,
      disabled: !onPersistSettings,
      title: t("profile.chip_info"),
    },
    {
      id: "brief",
      label: settings.briefDocMode === "fdd" ? "FDD" : "Brief",
      kind: "brief" as const,
      pressed: settings.generateBrief,
      disabled: !onPersistSettings || !briefServiceReady(settings),
      title: !briefServiceReady(settings)
        ? settings.briefProvider === "gemini"
          ? t("profile.chip_brief_needs_key")
          : t("profile.chip_brief_needs_service")
        : settings.briefDocMode === "fdd"
          ? t("profile.chip_fdd")
          : t("profile.chip_brief"),
    },
  ];

  const [briefPrivacyPending, setBriefPrivacyPending] = useState(false);

  const toggleOutputChip = useCallback(
    (id: "vtt" | "video" | "audio" | "info" | "brief") => {
      if (!onPersistSettings) return;
      let next: AppSettings = { ...settings };
      if (id === "vtt") {
        next = quickToggleWebVtt(settings);
      } else if (id === "video") {
        next.keepDownloadedVideo = !settings.keepDownloadedVideo;
      } else if (id === "audio") {
        next.keepDownloadedAudio = !settings.keepDownloadedAudio;
      } else if (id === "brief") {
        const toggled = quickToggleBrief(settings);
        if (!toggled) {
          // Show privacy warning first — don't enable yet
          setBriefPrivacyPending(true);
          return;
        }
        next = toggled;
        queue.setScenarioForPending(next.generateBrief ? "summary" : "text");
      } else {
        next.keepMediaInfo = !settings.keepMediaInfo;
      }
      void onPersistSettings(reconcileProfileId(next));
    },
    [onPersistSettings, queue, settings],
  );

  const handleBriefPrivacyConfirm = useCallback(() => {
    if (!onPersistSettings) return;
    setBriefPrivacyPending(false);
    queue.setScenarioForPending("summary");
    void onPersistSettings(reconcileProfileId(confirmBriefPrivacy(settings)));
  }, [onPersistSettings, queue, settings]);

  const handleBriefPrivacyCancel = useCallback(() => {
    setBriefPrivacyPending(false);
  }, []);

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
        // Only affects newly added items. Already queued rows keep their own.
        onChange={(event) => setBatchLanguage(event.target.value || null)}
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
  const selected = items.find((it) => it.id === choice);
  const startable = items.some(canStart);
  const startDisabled =
    !readinessComplete ||
    queueRunning ||
    queueLoad.status === "loading" ||
    busyItemIds.size > 0 ||
    !startable;

  // One main action on the screen.
  const selectedStatus = selected && itemStatus(selected);
  // A finished or stopped record has its own way on: no run of the queue there.
  const ownWayOn = selectedStatus === "done" || selectedStatus === "cancelled";
  const startIsPrimary = selected
    ? !ownWayOn && (startable || queueRunning)
    : pendingUrlCount === 0 && startable;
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
  for (const it of items) {
    if (it.acquire.status === "running" || it.transcribe.status === "running") {
      percents[it.id] = progressOf(it, itemProgress[it.id], false)?.subtaskPercent;
    }
  }

  const existing = items.filter((it) => existingIds.includes(it.id));

  const choose = (id: string) => {
    setChoice(id);
    setSheetOpen(false);
  };

  const feedFooter =
    items.length > 0 ? (
      <>
        {items.some((it) => ["done", "error", "cancelled"].includes(itemStatus(it))) ? (
          <button type="button" onClick={clearDone} disabled={briefRetries.size > 0}>
            {t("btn.clear_done")}
          </button>
        ) : null}
        <button
          type="button"
          onClick={() => setConfirmingClear(true)}
          disabled={briefRetries.size > 0}
        >
          {t("btn.clear_all")}
        </button>
      </>
    ) : null;

  return (
    <section
      className="queue-panel shell"
      aria-label={t("panel_aria")}
      data-testid="queue-panel"
      data-queue-running={queueRunning ? "true" : "false"}
    >
      {consent.dialog}
      {confirmingClear ? (
        <Modal
          title={tShell("clear.title")}
          confirm={tShell("clear.confirm")}
          cancel={tShell("clear.cancel")}
          onConfirm={() => void clearAll()}
          onCancel={() => setConfirmingClear(false)}
        >
          <p>{tShell("clear.body")}</p>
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
          {items.length > 0 ? ` · ${items.length}` : ""}
        </button>
        <button type="button" onClick={() => choose("new")}>
          <span aria-hidden="true">+ </span>
          {tShell("feed.new")}
        </button>
      </div>

      <RecordFeed
        items={items}
        selectedId={selected?.id ?? null}
        percents={percents}
        onSelect={choose}
        onNew={() => choose("new")}
        open={sheetOpen}
        onClose={() => setSheetOpen(false)}
        footer={feedFooter}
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

        {retryError && items.some((it) => it.id === retryError.id) ? (
          <div
            className="settings-alert settings-alert--error"
            role="alert"
            data-testid="queue-retry-error"
          >
            <p>{t("error.release_failed", { title: retryError.displayLabel })}</p>
          </div>
        ) : null}

        {/* The add screen stays mounted: what was typed is not lost. */}
        <div className="add-screen" hidden={selected !== undefined}>
          <header className="queue-intro">
            {items.length === 0 ? <Wave /> : null}
            <h2>{t("workspace.title")}</h2>
            <p>{tShell("add.tagline")}</p>
          </header>

          {existing.map((it) => (
            <div className="exists-notice" role="status" key={it.id}>
              <p>{tShell("exists.body", { title: recordTitle(it) })}</p>
              <button type="button" onClick={() => choose(it.id)}>
                {tShell("exists.open")}
              </button>
              <button type="button" disabled={queueRunning} onClick={() => redoRecord(it.id)}>
                {tShell("exists.redo")}
              </button>
            </div>
          ))}

          <section className="source-composer">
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
                {tShell("add.drop_hint")}
              </p>
              <div className="queue-toolbar">
                <button type="button" onClick={() => void addFilesViaDialog()}>
                  {t("btn.add_files")}
                </button>
                <button type="button" onClick={() => void addFolder()}>
                  {t("btn.add_folder")}
                </button>
              </div>
            </div>

            <div className="source-composer-actions">
              {languageSelect}
              <button
                type="button"
                className={startIsPrimary ? "motion-button--add" : "primary motion-button--add"}
                data-testid="add-urls"
                onClick={addUrlsFromDraft}
              >
                {addUrlsLabel}
              </button>
            </div>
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
                <span>{t("profile.output")}</span>
                <div
                  className="format-plaques"
                  role="group"
                  aria-label={t("profile.output")}
                >
                  {outputFormatChips.map((chip) => (
                    <button
                      key={chip.id}
                      type="button"
                      className={[
                        "format-plaque",
                        `format-plaque--${chip.kind}`,
                        chip.pressed ? "format-plaque--on" : "format-plaque--off",
                      ].join(" ")}
                      aria-pressed={chip.pressed}
                      disabled={chip.disabled}
                      title={chip.title}
                      data-testid={`output-chip-${chip.id}`}
                      onClick={() => {
                        if (chip.id === "txt") return;
                        toggleOutputChip(chip.id as "vtt" | "video" | "audio" | "info" | "brief");
                      }}
                    >
                      {chip.label}
                    </button>
                  ))}
                </div>
              </div>
            </div>
            {briefPrivacyPending && (
              <div className="brief-privacy-warning" role="alert">
                <strong>{t("profile.brief_privacy_title")}</strong>
                <p>
                  {settings.briefProvider !== "openaiCompatible"
                    ? t("profile.brief_privacy_warning")
                    : isLocalAddress(settings.briefBaseUrl)
                      ? t("profile.brief_privacy_local")
                      : t("profile.brief_privacy_service", { address: settings.briefBaseUrl })}
                </p>
                <div className="brief-privacy-actions">
                  <button type="button" onClick={handleBriefPrivacyConfirm}>
                    {t("profile.brief_privacy_confirm")}
                  </button>
                  <button type="button" onClick={handleBriefPrivacyCancel}>
                    {t("profile.brief_privacy_cancel")}
                  </button>
                </div>
              </div>
            )}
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

          {ocrEstimate !== null && ocrEstimate.imageCount > 0 && (
            <div className="ocr-cost-badge">
              🖼 {ocrEstimate.imageCount} image{ocrEstimate.imageCount !== 1 ? "s" : ""}/doc
              {settings.geminiModel === "gemini-2.5-flash-lite"
                ? ` — est. $${ocrEstimate.flashLiteCostUsd.toFixed(4)}`
                : ` — est. $${ocrEstimate.flashCostUsd.toFixed(4)}`}
              {settings.geminiFreeTier &&
                ` | ~${Math.ceil(ocrEstimate.freeTierSeconds / 60)} min on free tier`}
            </div>
          )}
        </div>

        {selected ? (
          <RecordView
            key={selected.id}
            item={selected}
            progress={progressOf(selected, itemProgress[selected.id], briefRetries.has(selected.id))}
            primary={recordPrimary}
            retryDisabled={queueRunning || busyItemIds.has(selected.id)}
            continueDisabled={
              !readinessComplete || queueRunning || busyItemIds.has(selected.id)
            }
            briefRunning={briefRetries.has(selected.id)}
            showBrief={selected.scenario === "summary" || briefServiceReady(settings)}
            onContinue={() => continueRecord(selected.id)}
            onRetry={() => void retryStage(selected)}
            onRedo={() => redoRecord(selected.id)}
            onRemove={() => void removeRecord(selected)}
            onOpenFile={(path) => void openTranscriptFile(path)}
            onReveal={(path) => void revealTranscriptInFolder(path)}
            onBrief={() => makeSummaryForItem(selected)}
            onCancelBrief={() => queue.cancelBrief(selected.id)}
            onLanguageChange={changeItemLanguage}
            onOpenSubtaskLink={openSubtaskLink}
          />
        ) : null}

        {failedUrlCount > 0 ? (
          <div className="broken-links-save" hidden={selected !== undefined}>
            <input
              className="broken-links-input"
              type="text"
              value={brokenLinksPath}
              // The catalogs escape the backslash twice.
              placeholder={t("broken_links.path_placeholder").replace(/\\\\/g, "\\")}
              onChange={(e) => setBrokenLinksPath(e.target.value)}
              aria-label={t("broken_links.path_label")}
            />
            <button
              type="button"
              data-testid="save-broken-links"
              onClick={() => void saveBrokenLinks()}
            >
              {t("btn.save_broken_links")}
            </button>
          </div>
        ) : null}

        {/* Always in sight: the run of the whole queue. */}
        <div
          className="queue-run-row batch-bar"
          hidden={items.length === 0 || (ownWayOn && !queueRunning)}
        >
          {ownWayOn ? null : (
            <button
              type="button"
              className={startIsPrimary ? "primary motion-button--start" : "motion-button--start"}
              data-testid="start-queue"
              disabled={startDisabled}
              onClick={() => void startQueue()}
            >
              {t("btn.start")}
            </button>
          )}

          {queueRunning ? (
            <>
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
              <button type="button" data-testid="stop-all" onClick={() => stop("all")}>
                {t("btn.stop_all")}
              </button>
            </>
          ) : null}
        </div>

        <div className="log-panel">
          <div className="log-header">
            <button
              type="button"
              className="log-toggle"
              aria-expanded={logVisible}
              aria-controls="queue-log-body"
              onClick={() => setLogVisible((v) => !v)}
            >
              {logVisible ? t("log.hide") : t("log.show")}
            </button>
            {logVisible || logLines.length > 0 ? (
              <div className="log-header-actions">
                <label className="log-filter">
                  <input
                    type="checkbox"
                    checked={showDownloadPercents}
                    onChange={(e) => setShowDownloadPercents(e.target.checked)}
                  />
                  <span>{t("log.show_percents")}</span>
                </label>
                <button type="button" onClick={() => void openLogFile()}>
                  {t("log.open_file")}
                </button>
                <button type="button" onClick={copyLog}>
                  {t("log.copy")}
                </button>
              </div>
            ) : null}
          </div>
          <pre
            className={logVisible ? "log-body" : "log-body sr-only"}
            id="queue-log-body"
            data-testid="queue-log"
          >
            {visibleLogLines.length === 0 ? t("log.empty") : visibleLogLines.join("\n")}
          </pre>
        </div>
      </div>
    </section>
  );
}

/** Strip `list=` from a YouTube watch URL so retry enqueues a single video,
 * not the whole playlist again. */
export function stripPlaylistParams(url: string): string {
  try {
    const u = new URL(url);
    u.searchParams.delete("list");
    u.searchParams.delete("index");
    u.searchParams.delete("start_radio");
    return u.toString();
  } catch {
    return url;
  }
}
