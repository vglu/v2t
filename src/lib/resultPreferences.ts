/**
 * Card 202: the choices about the result that are remembered between runs, each
 * with one source: the saved settings. The screen and "Settings" both read these
 * functions' view of `AppSettings`, so they cannot show different things.
 */
import type { Scenario } from "../types/queue";
import type { AppSettings } from "../types/settings";

/** The mode of adding ("Get text" / "Summary") is the saved `generateBrief`. */
export function modeOf(settings: Pick<AppSettings, "generateBrief">): Scenario {
  return settings.generateBrief ? "summary" : "text";
}

/** The settings with the mode written; the same object when nothing changes. */
export function withMode(settings: AppSettings, mode: Scenario): AppSettings {
  const generateBrief = mode === "summary";
  return settings.generateBrief === generateBrief ? settings : { ...settings, generateBrief };
}

/** What a switch of "what to save" is in the settings. The text is always saved. */
export const SAVE_CHOICE_FIELDS = {
  vtt: "exportWebVtt",
  video: "keepDownloadedVideo",
  audio: "keepDownloadedAudio",
  info: "keepMediaInfo",
  brief: "generateBrief",
} as const satisfies Record<string, keyof AppSettings>;

export type SaveChoiceId = keyof typeof SAVE_CHOICE_FIELDS;

/** "What to save" as one object. */
export type SaveChoice = { txt: true } & Record<SaveChoiceId, boolean>;

export function saveChoiceOf(settings: AppSettings): SaveChoice {
  return {
    txt: true,
    vtt: settings.exportWebVtt,
    video: settings.keepDownloadedVideo,
    audio: settings.keepDownloadedAudio,
    info: settings.keepMediaInfo,
    brief: settings.generateBrief,
  };
}

/** The settings with the changed switches written. The text cannot be turned off. */
export function withSaveChoice(
  settings: AppSettings,
  change: Partial<Record<SaveChoiceId | "txt", boolean>>,
): AppSettings {
  const next: AppSettings = { ...settings };
  for (const id of Object.keys(SAVE_CHOICE_FIELDS) as SaveChoiceId[]) {
    const value = change[id];
    if (value !== undefined) next[SAVE_CHOICE_FIELDS[id]] = value;
  }
  return next;
}
