/** Card 115: what the section of components says and offers, from the statuses of cards 111/113. */
import type { ComponentErrorView, ComponentStatus } from "../types/components";
import type { ModelErrorView, ModelStatus } from "../types/models";
import type { AppSettings, DependencyReport } from "../types/settings";

export const VAD_ID = "silero-vad";
export const RECOMMENDED_MODEL = "large-v3-turbo-q8_0";
/** The components of whisper-cli (ADR 0006): the processor build and the Vulkan build (Windows). */
export const WHISPER_CLI = "whisper-cli";
export const WHISPER_VULKAN = "whisper-cli-vulkan";

export type ComponentState =
  | "ready"
  | "missing"
  | "update"
  | "damaged"
  | "manual"
  | "busy"
  | "unavailable"
  | "incompatible";

export function componentState(c: ComponentStatus, windows: boolean): ComponentState {
  if (c.busy) return "busy";
  if (c.source === "manual") return "manual";
  if (c.error) return "damaged";
  // Elsewhere the manifest offers only the entries built for that platform (whisper-cli on macOS).
  if (!windows && !c.platformBuild) return c.source ? "ready" : "unavailable";
  if (!c.source) return c.compatible ? "missing" : "incompatible";
  if (c.updateAvailable) return c.compatible ? "update" : "incompatible";
  return "ready";
}

export const SPEAKERS = "speakers";

export const toMb = (bytes: number) => Math.ceil(bytes / (1024 * 1024));

export type Needed = { kind: "component" | "model"; id: string; bytes: number; redownload: boolean };

type Used = Pick<AppSettings, "transcriptionMode" | "whisperModel" | "whisperAcceleration">;

/**
 * Whether a first text needs this with these settings. whisper-cli only for a transcription on
 * this computer; its Vulkan build only when chosen. What tells speakers apart is offered on a
 * record (card 156), never for a first text.
 */
export function isRequiredComponent(name: string, settings: Used): boolean {
  const local = settings.transcriptionMode === "localWhisper";
  if (name === WHISPER_VULKAN) return local && settings.whisperAcceleration === "vulkan";
  return name !== SPEAKERS && (name !== WHISPER_CLI || local);
}

export const isRequiredModel = (id: string, settings: Used): boolean =>
  settings.transcriptionMode === "localWhisper" && settings.whisperModel === id;

/** What a first text still lacks and can be downloaded: only what these settings use. */
export function neededDownloads(
  components: ComponentStatus[],
  models: ModelStatus[],
  settings: Pick<AppSettings, "transcriptionMode" | "whisperModel" | "whisperAcceleration">,
  windows: boolean,
  /** While a record is worked on nothing in use is replaced: a damaged model waits. */
  jobRunning = false,
): Needed[] {
  const list: Needed[] = components
    .filter((c) => isRequiredComponent(c.name, settings) && componentState(c, windows) === "missing")
    .map((c) => ({ kind: "component", id: c.name, bytes: c.sizeBytes, redownload: false }));
  if (settings.transcriptionMode !== "localWhisper") return list;
  const model = models.find((m) => m.id === settings.whisperModel);
  const waits = jobRunning && model?.state === "damaged";
  if (model && model.downloadable && model.state !== "ready" && !waits) {
    const damaged = model.state === "damaged";
    const have = model.state === "partial" ? model.bytesOnDisk : 0;
    list.push({
      kind: "model",
      id: model.id,
      bytes: Math.max(0, model.sizeBytes - have),
      redownload: damaged,
    });
  }
  return list;
}

type RunSettings = Used & Pick<AppSettings, "ytDlpJsRuntimes" | "whisperCliPath">;

/**
 * Card 219: what a press of "Get text" downloads before the run: of `neededDownloads` only what
 * this run uses and the pipeline does not find, and for recognition here the small pack that finds
 * speech when it is missing. The same rules as REST (`provision.rs`).
 */
export function runDownloads(
  components: ComponentStatus[],
  models: ModelStatus[],
  settings: RunSettings,
  windows: boolean,
  run: {
    /** The run takes a link. */
    links: boolean;
    found: Partial<
      Pick<DependencyReport, "ffmpegFound" | "ytDlpFound" | "whisperCliFound" | "whisperModelReady">
    > | null;
  },
  jobRunning = false,
): Needed[] {
  const skipped: Record<string, boolean | undefined> = {
    ffmpeg: run.found?.ffmpegFound,
    "yt-dlp": !run.links || run.found?.ytDlpFound,
    deno: !run.links || Boolean(settings.ytDlpJsRuntimes?.trim()),
    [WHISPER_CLI]: run.found?.whisperCliFound,
    [WHISPER_VULKAN]: Boolean(settings.whisperCliPath?.trim()),
  };
  const list = neededDownloads(components, models, settings, windows, jobRunning).filter(
    (n) => !skipped[n.id] && !(n.kind === "model" && run.found?.whisperModelReady),
  );
  // Asked for by itself: a cancel or a failure may have left it out after the model arrived.
  const vad = models.find((m) => m.id === VAD_ID);
  const local = settings.transcriptionMode === "localWhisper";
  const waits = jobRunning && vad?.state === "damaged";
  if (local && vad?.downloadable && vad.state !== "ready" && !waits) {
    list.push({ kind: "model", id: vad.id, bytes: vad.sizeBytes, redownload: vad.state === "damaged" });
  }
  return list;
}

export type Failure = {
  code: string;
  neededMb?: number | null;
  freeMb?: number | null;
  place?: string | null;
};

/** The code the engine gave; the words are never matched. */
export function failureOf(thrown: unknown): Failure {
  const view = (thrown ?? {}) as Partial<ComponentErrorView & ModelErrorView>;
  const code = view.code ?? view.key?.split(".").pop() ?? "other";
  return { code, neededMb: view.neededMb, freeMb: view.freeMb, place: view.place };
}

const oneOf = <T extends string>(list: readonly T[], value: string): value is T =>
  (list as readonly string[]).includes(value);

/** The codes of a component with words of their own; the rest say "other". */
const COMPONENT_WORDS = ["checksum", "network", "probe_failed", "busy", "disk", "settings"] as const;
/** The same for a model: the words of `models.error`. */
const MODEL_WORDS = [
  "not_downloadable",
  "damaged",
  "checksum",
  "too_large",
  "network",
  "cancelled",
  "disk",
  "busy",
  "settings",
] as const;

export function failureKey(kind: "component" | "model", code: string) {
  if (code === "no_space") {
    return kind === "model" ? ("components.error.no_space_model" as const) : ("components.error.no_space" as const);
  }
  if (kind === "model" && oneOf(MODEL_WORDS, code)) return `models.error.${code}` as const;
  if (kind === "component" && oneOf(COMPONENT_WORDS, code)) return `components.error.${code}` as const;
  return "components.error.other" as const;
}

const PURPOSES = [
  "fast_accurate",
  "balanced_light",
  "saving",
  "max_accuracy",
  "middle",
  "light",
  "light_saving",
  "weak_pc",
  "weakest",
  "vad",
] as const;

/** The text of the purpose the catalogue names (`settings.models.purpose.<name>`). */
export function purposeKey(key: string) {
  const name = key.split(".").pop() ?? "";
  return oneOf(PURPOSES, name) ? (`models.purpose.${name}` as const) : null;
}

/**
 * The memory of the computer in MB as the web view tells it, or null. Chromium rounds it and says
 * 8 at most, so it can only tell that a computer is small.
 */
export function memoryMb(): number | null {
  const gb = (navigator as unknown as { deviceMemory?: number }).deviceMemory;
  return typeof gb === "number" && gb > 0 ? Math.round(gb * 1024) : null;
}
