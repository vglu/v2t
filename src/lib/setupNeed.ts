/**
 * Card 205: the one place that says what the chosen action still needs. The line in the foot of
 * "New record", the button, the mark on "Components" and "download and get the text" all ask it.
 */
import type { AppSettings, DependencyReport } from "../types/settings";
import type { Blocker } from "./addInput";

/** What the person is about to do: where the media comes from. */
export type SetupAction = {
  /** A link needs the download component; a file and a folder do not. */
  source: "link" | "file" | "folder";
};

type Settings = Pick<AppSettings, "outputDir" | "apiKey" | "transcriptionMode">;

/** What is known of the setup, apart from the action: the first lack and whether links can be fetched. */
export type SetupFacts = { lack: Blocker | null; ytDlpFound: boolean };

/** What no download can bring: asked before anything is downloaded (card 219). */
export function lackBesidesDownloads(settings: Settings): Blocker | null {
  if (!settings.outputDir?.trim()) return "output";
  if (settings.transcriptionMode === "httpApi" && !settings.apiKey?.trim()) return "apiKey";
  return null;
}

/** The first thing every run still lacks, whatever it takes. */
function firstLack(deps: DependencyReport | null, settings: Settings): Blocker | null {
  if (!deps) return "setup";
  if (!deps.ffmpegFound) return "ffmpeg";
  const own = lackBesidesDownloads(settings);
  if (own) return own;
  if (settings.transcriptionMode === "httpApi") return null;
  if (settings.transcriptionMode === "browserWhisper") return null;
  return deps.whisperCliFound && deps.whisperModelReady ? null : "whisper";
}

export function setupFacts(deps: DependencyReport | null, settings: Settings): SetupFacts {
  return { lack: firstLack(deps, settings), ytDlpFound: deps?.ytDlpFound ?? false };
}

/** The need of an action, from facts already known (the screen that holds them without the report). */
export function setupNeedFrom(action: SetupAction, facts: SetupFacts): Blocker | null {
  if (facts.lack) return facts.lack;
  return action.source === "link" && !facts.ytDlpFound ? "ytdlp" : null;
}

/** What the action still needs, or null when it can start. */
export function setupNeed(
  action: SetupAction,
  deps: DependencyReport | null,
  settings: Settings,
): Blocker | null {
  return setupNeedFrom(action, setupFacts(deps, settings));
}

/** The mark on "Components": a component is missing for some action, or one has an update. */
export function componentsMark(
  deps: DependencyReport | null,
  settings: Settings,
  updateAvailable: boolean,
): boolean {
  if (updateAvailable) return true;
  if (!deps) return false;
  if (!deps.ffmpegFound || !deps.ytDlpFound) return true;
  return settings.transcriptionMode === "localWhisper" && !(deps.whisperCliFound && deps.whisperModelReady);
}
