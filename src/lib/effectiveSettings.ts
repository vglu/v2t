/**
 * Dependency rules between settings (card 78): saved settings + input →
 * effective settings + why. Stub: no rule yet.
 */
import type { AppSettings, BriefModelProfile } from "../types/settings";

export type SourceKind = "url" | "file" | "vision";

export type ReasonCode = string;

export type Reason = {
  field: string;
  requested: boolean | string;
  effective: boolean | string;
  reasonCode: ReasonCode;
};

export type EffectiveSettings = Pick<
  AppSettings,
  | "exportWebVtt"
  | "labelSpeakers"
  | "diarizeSpeakers"
  | "generateBrief"
  | "keepMediaInfo"
  | "useSubtitlesWhenAvailable"
  | "keepSrt"
  | "keepDownloadedVideo"
  | "keepDownloadedAudio"
> & { briefModelProfile: BriefModelProfile; reasons: Reason[] };

export function effectiveSettings(saved: AppSettings, _source: SourceKind): EffectiveSettings {
  return {
    exportWebVtt: saved.exportWebVtt,
    labelSpeakers: saved.labelSpeakers,
    diarizeSpeakers: saved.diarizeSpeakers,
    generateBrief: saved.generateBrief,
    keepMediaInfo: saved.keepMediaInfo,
    useSubtitlesWhenAvailable: saved.useSubtitlesWhenAvailable,
    keepSrt: saved.keepSrt,
    keepDownloadedVideo: saved.keepDownloadedVideo,
    keepDownloadedAudio: saved.keepDownloadedAudio,
    briefModelProfile: saved.briefModelProfile,
    reasons: [],
  };
}

export type RestOutputOptions = { exportWebVtt?: boolean; labelSpeakers?: boolean };

/** What the Rust REST handler does with these two request options. */
export function applyRestOutputOptions(
  saved: AppSettings,
  options: RestOutputOptions,
): { settings: AppSettings; forced: Reason | null } {
  return { settings: { ...saved, ...options }, forced: null };
}

/** The VTT quick toggle: what gets saved. */
export function quickToggleWebVtt(saved: AppSettings): AppSettings {
  return { ...saved };
}

/** The Brief quick toggle: what gets saved, or `null` to ask about privacy first. */
export function quickToggleBrief(saved: AppSettings): AppSettings | null {
  return { ...saved };
}

export function confirmBriefPrivacy(saved: AppSettings): AppSettings {
  return { ...saved };
}
