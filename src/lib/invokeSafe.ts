import type {
  AcquireOutcome,
  BrowserTrackInfo,
  ProcessQueueItemOutcome,
  ProcessQueueItemResult,
  StageFailure,
} from "../types/job";
import { StageError } from "../types/job";
import type { PrepareAudioResult } from "../types/pipeline";
import type {
  AppSettings,
  CostEstimate,
  DependencyReport,
  DownloadedMediaTools,
  DownloadedWhisperCli,
  GpuInfo,
  InstalledDeno,
  ModelValidationResult,
  WhisperAcceleration,
  WhisperModelMeta,
} from "../types/settings";
import type { ArtifactRef, QueueItem as PersistedQueueItem } from "../types/queue";
import type { TimedTranscript } from "../types/timedTranscript";
import type { DiskFacts } from "./queueLifecycle/types";

export type LoadSettingsResult =
  | { status: "loaded"; settings: AppSettings }
  /** Not running inside Tauri (vite dev, e2e): there are no stored settings. */
  | { status: "unavailable" }
  /** Stored settings exist but were not read: they must not be overwritten. */
  | { status: "failed"; error: string };

export async function loadSettings(): Promise<LoadSettingsResult> {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return { status: "loaded", settings: await invoke<AppSettings>("load_settings") };
  } catch (e) {
    if (!("__TAURI_INTERNALS__" in window)) return { status: "unavailable" };
    return { status: "failed", error: e instanceof Error ? e.message : String(e) };
  }
}

export async function saveSettings(settings: AppSettings): Promise<boolean> {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("save_settings", { settings });
    return true;
  } catch {
    return false;
  }
}

export async function checkDependencies(s: {
  ffmpegPath: string | null;
  ytDlpPath: string | null;
  whisperCliPath: string | null;
  transcriptionMode: string;
  whisperModel: string;
  whisperModelsDir: string | null;
}): Promise<DependencyReport | null> {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return await invoke<DependencyReport>("check_dependencies", {
      ffmpegPathOverride: s.ffmpegPath,
      ytDlpPathOverride: s.ytDlpPath,
      whisperCliPathOverride: s.whisperCliPath,
      transcriptionMode: s.transcriptionMode,
      whisperModel: s.whisperModel,
      whisperModelsDir: s.whisperModelsDir,
    });
  } catch {
    return null;
  }
}

export async function scanMediaFolder(
  path: string,
  recursive: boolean,
): Promise<string[] | null> {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return await invoke<string[]>("scan_media_folder", { path, recursive });
  } catch {
    return null;
  }
}

export type ExpandMediaPathsResult = {
  files: string[];
  emptyFolders: string[];
  skippedNonMedia: string[];
  errors: string[];
};

/** Expand a drag-drop mix of files and folders into media file paths. */
export async function expandMediaPaths(
  paths: string[],
  recursive: boolean,
): Promise<ExpandMediaPathsResult | null> {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return await invoke<ExpandMediaPathsResult>("expand_media_paths", {
      paths,
      recursive,
    });
  } catch {
    return null;
  }
}

export async function prepareMediaAudio(
  source: string,
  sourceKind: "url" | "file",
  ffmpegPath: string | null,
  ytDlpPath: string | null,
  ytDlpJsRuntimes: string | null = null,
): Promise<PrepareAudioResult> {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return await invoke<PrepareAudioResult>("prepare_media_audio", {
      source,
      sourceKind,
      ffmpegPathOverride: ffmpegPath,
      ytDlpPathOverride: ytDlpPath,
      ytDlpJsRuntimes,
    });
  } catch (e) {
    const msg =
      typeof e === "string"
        ? e
        : e instanceof Error
          ? e.message
          : "invoke failed (run inside Tauri app)";
    throw new Error(msg);
  }
}

export async function sessionLogAppendUi(message: string): Promise<void> {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("session_log_append_ui", { message });
  } catch {
    /* web / tests */
  }
}

export async function openSessionLog(): Promise<boolean> {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("open_session_log");
    return true;
  } catch {
    return false;
  }
}

export async function cancelQueueJob(jobId: string | null): Promise<void> {
  if (!jobId) return;
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("cancel_queue_job", { jobId });
  } catch {
    /* web / tests */
  }
}

export async function saveFailedLinks(args: {
  linksFilePath: string;
  failedUrls: string[];
  unsupportedUrls?: string[];
  copyToDir?: string | null;
}): Promise<number | null> {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    const { linksFilePath, failedUrls, unsupportedUrls, copyToDir } = args;
    return await invoke<number>("save_failed_links", {
      linksFilePath,
      failedUrls,
      unsupportedUrls: unsupportedUrls ?? [],
      copyToDir: copyToDir ?? null,
    });
  } catch {
    return null;
  }
}

export async function listWhisperModels(): Promise<WhisperModelMeta[] | null> {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return await invoke<WhisperModelMeta[]>("list_whisper_models");
  } catch {
    return null;
  }
}

export async function defaultDocumentsDir(): Promise<string | null> {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return await invoke<string>("default_documents_dir");
  } catch {
    return null;
  }
}

export async function downloadMediaTools(): Promise<DownloadedMediaTools> {
  const { invoke } = await import("@tauri-apps/api/core");
  return await invoke<DownloadedMediaTools>("download_media_tools");
}

export async function ytDlpVersion(
  ytDlpPathOverride?: string | null,
): Promise<string | null> {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return await invoke<string>("yt_dlp_version", {
      ytDlpPathOverride: ytDlpPathOverride ?? null,
    });
  } catch {
    return null;
  }
}

export async function downloadWhisperCli(
  acceleration?: WhisperAcceleration,
): Promise<DownloadedWhisperCli> {
  const { invoke } = await import("@tauri-apps/api/core");
  return await invoke<DownloadedWhisperCli>("download_whisper_cli", {
    acceleration: acceleration ?? null,
  });
}

export async function detectGpu(): Promise<GpuInfo | null> {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return await invoke<GpuInfo>("detect_gpu");
  } catch {
    return null;
  }
}

export async function installDeno(): Promise<InstalledDeno> {
  const { invoke } = await import("@tauri-apps/api/core");
  return await invoke<InstalledDeno>("install_deno");
}

export async function defaultWhisperModelsDir(): Promise<string | null> {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return await invoke<string>("default_whisper_models_dir");
  } catch {
    return null;
  }
}

export async function downloadWhisperModel(
  modelId: string,
  modelsDir: string | null,
): Promise<void> {
  const { invoke } = await import("@tauri-apps/api/core");
  await invoke("download_whisper_model", {
    modelId,
    modelsDir,
  });
}

export async function processQueueItem(args: {
  jobId: string;
  jobIndex: number;
  source: string;
  sourceKind: "url" | "file";
  displayLabel: string;
  settings: AppSettings;
}): Promise<ProcessQueueItemOutcome> {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    const { settings, jobId, jobIndex, source, sourceKind, displayLabel } =
      args;
    return await invoke<ProcessQueueItemOutcome>("process_queue_item", {
      jobId,
      jobIndex,
      source,
      sourceKind,
      displayLabel,
      settings,
      ffmpegPathOverride: settings.ffmpegPath,
      ytDlpPathOverride: settings.ytDlpPath,
    });
  } catch (e) {
    const msg =
      typeof e === "string"
        ? e
        : e instanceof Error
          ? e.message
          : "invoke failed (run inside Tauri app)";
    throw new Error(msg);
  }
}

export async function acquireMediaItem(args: {
  jobId: string;
  jobIndex: number;
  source: string;
  sourceKind: "url" | "file";
  displayLabel: string;
  settings: AppSettings;
}): Promise<AcquireOutcome> {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    const { settings, jobId, jobIndex, source, sourceKind, displayLabel } = args;
    return await invoke<AcquireOutcome>("acquire_media_item", {
      jobId,
      jobIndex,
      source,
      sourceKind,
      displayLabel,
      settings,
    });
  } catch (e) {
    const msg =
      typeof e === "string"
        ? e
        : e instanceof Error
          ? e.message
          : "invoke failed (run inside Tauri app)";
    throw new Error(msg);
  }
}

export async function browserQueueJobFinish(args: {
  jobId: string;
  tracks: BrowserTrackInfo[];
  results: TimedTranscript[];
  workDir: string;
  deleteAudioAfter: boolean;
  outputDir: string;
  exportWebVtt: boolean;
  shouldStop: () => boolean;
}): Promise<ProcessQueueItemResult> {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    if (args.shouldStop()) {
      throw new Error("Job cancelled");
    }
    return await invoke<ProcessQueueItemResult>("browser_queue_job_finish", {
      jobId: args.jobId,
      tracks: args.tracks,
      results: args.results,
      workDir: args.workDir,
      deleteAudioAfter: args.deleteAudioAfter,
      outputDir: args.outputDir,
      exportWebVtt: args.exportWebVtt,
    });
  } catch (e) {
    if (e instanceof Error && e.message === "Job cancelled") {
      throw e;
    }
    const msg =
      typeof e === "string"
        ? e
        : e instanceof Error
          ? e.message
          : "browser_queue_job_finish failed";
    throw new Error(msg);
  }
}

function isStageFailure(e: unknown): e is StageFailure {
  if (typeof e !== "object" || e === null) return false;
  const failure = e as Partial<StageFailure>;
  return (
    typeof failure.message === "string" &&
    (failure.artifact === "kept" || failure.artifact === "missing")
  );
}

export async function transcribeArtifact(args: {
  jobId: string;
  jobIndex: number;
  source: string;
  sourceKind: "url" | "file";
  artifact: ArtifactRef;
  settings: AppSettings;
}): Promise<ProcessQueueItemResult> {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    const { settings, jobId, jobIndex, source, sourceKind, artifact } = args;
    return await invoke<ProcessQueueItemResult>("transcribe_artifact", {
      jobId,
      jobIndex,
      source,
      sourceKind,
      artifact,
      settings,
    });
  } catch (e) {
    if (isStageFailure(e)) throw new StageError(e);
    const msg =
      typeof e === "string"
        ? e
        : e instanceof Error
          ? e.message
          : "invoke failed (run inside Tauri app)";
    throw new Error(msg);
  }
}

export async function discardArtifact(artifact: ArtifactRef): Promise<void> {
  const { invoke } = await import("@tauri-apps/api/core");
  await invoke("discard_artifact", { artifact });
}

export async function discardTempWorkDir(workDir: string): Promise<void> {
  const { invoke } = await import("@tauri-apps/api/core");
  await invoke("discard_temp_work_dir", { workDir });
}

export async function releaseQueueJobSlot(jobId: string): Promise<void> {
  const { invoke } = await import("@tauri-apps/api/core");
  await invoke("release_queue_job_slot", { jobId });
}

export async function beginBrowserQueueJob(args: {
  jobId: string;
  jobIndex: number;
  source: string;
  displayLabel: string;
  settings: AppSettings;
  tracks: BrowserTrackInfo[];
}): Promise<BrowserTrackInfo[] | null> {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return await invoke<BrowserTrackInfo[] | null>("begin_browser_queue_job", args);
  } catch (e) {
    const msg =
      typeof e === "string"
        ? e
        : e instanceof Error
          ? e.message
          : "begin_browser_queue_job failed";
    throw new Error(msg);
  }
}

/** App version baked into the bundle (from `tauri.conf.json`). Authoritative
 * for "which build am I running". Returns null outside the Tauri runtime. */
export async function getAppVersion(): Promise<string | null> {
  try {
    const { getVersion } = await import("@tauri-apps/api/app");
    return await getVersion();
  } catch {
    return null;
  }
}

export interface ApiServerInfo {
  enabled: boolean;
  running: boolean;
  port: number;
  bearerToken: string;
  baseUrl: string;
}

export async function getApiServerInfo(): Promise<ApiServerInfo | null> {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return await invoke<ApiServerInfo>("get_api_server_info");
  } catch {
    return null;
  }
}

/** Re-read settings.json and (re)start/stop the API server to match. Throws on
 * failure (e.g. port busy) so the UI can show the reason. */
export async function apiServerApply(): Promise<ApiServerInfo> {
  const { invoke } = await import("@tauri-apps/api/core");
  return await invoke<ApiServerInfo>("api_server_apply");
}

export async function apiServerRegenerateToken(): Promise<ApiServerInfo> {
  const { invoke } = await import("@tauri-apps/api/core");
  return await invoke<ApiServerInfo>("api_server_regenerate_token");
}

export async function validateGeminiModel(
  apiKey: string,
  model: string,
): Promise<ModelValidationResult | null> {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return await invoke<ModelValidationResult>("validate_gemini_model", { apiKey, model });
  } catch {
    return null;
  }
}

export async function estimateOcrBatch(
  sources: string[],
): Promise<CostEstimate | null> {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    return await invoke<CostEstimate>("estimate_ocr_batch", { sources });
  } catch {
    return null;
  }
}

export type CastboxEpisode = {
  eid: number;
  title: string;
  url: string;
  releaseDate?: string | null;
};

export type CastboxChannel = {
  cid: number;
  title: string;
  episodes: CastboxEpisode[];
};

/** Expand Castbox channel URL → episode media URLs (throws on failure). */
export async function resolveCastboxChannel(url: string): Promise<CastboxChannel> {
  const { invoke } = await import("@tauri-apps/api/core");
  return await invoke<CastboxChannel>("resolve_castbox_channel", { url });
}

export type LoadUiQueueStateResult =
  | { status: "loaded"; items: PersistedQueueItem[]; disk: Record<string, DiskFacts> }
  /** Not running inside Tauri (vite dev, e2e): there is no stored queue. */
  | { status: "unavailable" }
  /** A stored queue may exist but was not read: it must not be overwritten. */
  | { status: "failed"; error: string };

/** Load the stored UI queue and what is on disk for its rows. */
export async function loadUiQueueState(): Promise<LoadUiQueueStateResult> {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    const state = await invoke<{ items: PersistedQueueItem[]; disk: Record<string, DiskFacts> }>(
      "load_ui_queue_state",
    );
    if (!Array.isArray(state?.items)) throw new Error("load_ui_queue_state returned no list");
    return { status: "loaded", ...state };
  } catch (e) {
    if (!("__TAURI_INTERNALS__" in window)) return { status: "unavailable" };
    return { status: "failed", error: e instanceof Error ? e.message : String(e) };
  }
}

/** Number of stored queue rows that could not be read (0 when unknown). */
export async function uiQueueUnreadRows(): Promise<number> {
  try {
    const { invoke } = await import("@tauri-apps/api/core");
    const count = await invoke<number>("ui_queue_unread_rows");
    return typeof count === "number" ? count : 0;
  } catch {
    return 0;
  }
}

/**
 * Run Brief (design-doc PDF) generation for a completed job item.
 * Returns the path to the generated PDF. Cancellation and failures are rejected.
 */
/** A summary of any finished TXT, SRT or VTT file; no recording is needed. */
export const briefFromTranscript = (jobId: string, path: string, settings: AppSettings) =>
  runBriefForItem(jobId, path, null, settings);

export async function runBriefForItem(
  jobId: string,
  transcriptPath: string,
  videoPath: string | null,
  settings: AppSettings,
): Promise<string> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<string>("run_brief_for_item", {
    jobId,
    transcriptPath,
    videoPath,
    settings,
  });
}
