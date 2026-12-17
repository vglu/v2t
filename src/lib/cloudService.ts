/**
 * The cloud recognition service (card 162, ADR 0012). OpenAI turns off
 * `whisper-1` and its relatives on 2027-02-26, and the replacement gives text
 * without phrase times, so a ready choice of Groq stands beside OpenAI. Both
 * speak the same OpenAI-style request; nothing here changes saved settings by
 * itself: a change is written only when the user presses a button.
 */
import type { AppSettings } from "../types/settings";

export type CloudPreset = {
  id: "groq" | "openai";
  baseUrl: string;
  model: string;
};

/** Keep in step with `src-tauri/src/cloud_service.rs`. */
export const GROQ: CloudPreset = {
  id: "groq",
  baseUrl: "https://api.groq.com/openai/v1",
  model: "whisper-large-v3-turbo",
};

export const OPENAI: CloudPreset = {
  id: "openai",
  baseUrl: "https://api.openai.com/v1",
  model: "whisper-1",
};

export const CLOUD_PRESETS: readonly CloudPreset[] = [GROQ, OPENAI];

/** The models OpenAI turns off on 26 February 2027 (design records, section 10). */
export const RETIRING_OPENAI_MODELS: readonly string[] = [
  "whisper-1",
  "gpt-4o-transcribe",
  "gpt-4o-mini-transcribe",
  "gpt-4o-transcribe-diarize",
];

/** The id the ready choice and "Switch to Groq" save under on the settings screen. */
export const CLOUD_FIELD = "cloudService";

/** The host of an address, lower case; `null` when it cannot be read. */
export function hostOf(address: string): string | null {
  const text = address.trim();
  if (!text) return null;
  try {
    return new URL(text.includes("://") ? text : `https://${text}`).hostname.toLowerCase();
  } catch {
    return null;
  }
}

const isOpenAiHost = (host: string | null) =>
  host !== null && (host === "openai.com" || host.endsWith(".openai.com"));

/** Which ready choice the saved address is; `custom` for any other. */
export function presetOf(settings: Pick<AppSettings, "apiBaseUrl">): CloudPreset["id"] | "custom" {
  const host = hostOf(settings.apiBaseUrl);
  if (host !== null && host === hostOf(GROQ.baseUrl)) return "groq";
  return isOpenAiHost(host) ? "openai" : "custom";
}

/**
 * Online recognition is saved to go through OpenAI with a model that is turned
 * off. A mode that does not use the service says nothing.
 */
export function usesRetiringOpenAiModel(
  settings: Pick<AppSettings, "transcriptionMode" | "apiBaseUrl" | "apiModel">,
): boolean {
  return (
    settings.transcriptionMode === "httpApi" &&
    isOpenAiHost(hostOf(settings.apiBaseUrl)) &&
    RETIRING_OPENAI_MODELS.includes(settings.apiModel.trim().toLowerCase())
  );
}

/**
 * The fields a choice of a ready service writes. The key of recognition has one
 * cell that is not tied to an address, so a change of host clears it in the same
 * save: the old key is never sent to the new host, and the user enters a new one.
 */
export function presetChange(
  current: Pick<AppSettings, "apiBaseUrl">,
  preset: CloudPreset,
): Partial<AppSettings> {
  const patch: Partial<AppSettings> = { apiBaseUrl: preset.baseUrl, apiModel: preset.model };
  if (hostOf(current.apiBaseUrl) !== hostOf(preset.baseUrl)) patch.apiKey = "";
  return patch;
}

/** What pressing "Switch to Groq" writes, on top of the file as it is then. */
export const switchToGroq = (fresh: AppSettings): Partial<AppSettings> =>
  presetChange(fresh, GROQ);
