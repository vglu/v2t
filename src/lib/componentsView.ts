/** Card 115: what the section of components says and offers, from the statuses of cards 111/113. */
import type { ComponentErrorView, ComponentStatus } from "../types/components";
import type { ModelErrorView, ModelStatus } from "../types/models";
import type { AppSettings } from "../types/settings";

export const VAD_ID = "silero-vad";
export const RECOMMENDED_MODEL = "large-v3-turbo";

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
  // The manifest offers Windows programs only.
  if (!windows) return c.source ? "ready" : "unavailable";
  if (!c.source) return c.compatible ? "missing" : "incompatible";
  if (c.updateAvailable) return c.compatible ? "update" : "incompatible";
  return "ready";
}

export const toMb = (bytes: number) => Math.ceil(bytes / (1024 * 1024));

export type Needed = { kind: "component" | "model"; id: string; bytes: number; redownload: boolean };

/** What a first text still lacks and can be downloaded: only what these settings use. */
export function neededDownloads(
  components: ComponentStatus[],
  models: ModelStatus[],
  settings: Pick<AppSettings, "transcriptionMode" | "whisperModel">,
  windows: boolean,
): Needed[] {
  const list: Needed[] = components
    .filter((c) => componentState(c, windows) === "missing")
    .map((c) => ({ kind: "component", id: c.name, bytes: c.sizeBytes, redownload: false }));
  if (settings.transcriptionMode !== "localWhisper") return list;
  const model = models.find((m) => m.id === settings.whisperModel);
  if (model && model.downloadable && model.state !== "ready") {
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

export type Failure = { code: string; neededMb?: number | null; freeMb?: number | null };

/** The code the engine gave; the words are never matched. */
export function failureOf(thrown: unknown): Failure {
  const view = (thrown ?? {}) as Partial<ComponentErrorView & ModelErrorView>;
  const code = view.code ?? view.key?.split(".").pop() ?? "other";
  return { code, neededMb: view.neededMb, freeMb: view.freeMb };
}

/** The codes that have words of their own; the rest say "other". */
export const FAILURE_WORDS = ["checksum", "network", "no_space", "probe_failed", "busy", "disk"] as const;

export function failureWords(code: string): (typeof FAILURE_WORDS)[number] | "other" {
  if (code === "too_large") return "checksum";
  return (FAILURE_WORDS as readonly string[]).includes(code)
    ? (code as (typeof FAILURE_WORDS)[number])
    : "other";
}

/**
 * The memory of the computer in MB as the web view tells it, or null. Chromium rounds it and says
 * 8 at most, so it can only tell that a computer is small.
 */
export function memoryMb(): number | null {
  const gb = (navigator as unknown as { deviceMemory?: number }).deviceMemory;
  return typeof gb === "number" && gb > 0 ? Math.round(gb * 1024) : null;
}
