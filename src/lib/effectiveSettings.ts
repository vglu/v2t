/**
 * Dependency rules between settings (card 78): saved settings + input →
 * effective settings + why. The one place for these rules in the window;
 * `src-tauri/src/effective_settings.rs` mirrors it and both read
 * `src/types/effective-settings.cases.json`.
 *
 * The values describe the speech recognition route (and OCR for `"vision"`).
 * The subtitle shortcut, when it finds subtitles, never reaches that route.
 */
import type { AppSettings, BriefModelProfile } from "../types/settings";

export type SourceKind = "url" | "file" | "vision";

export type ReasonCode =
  | "visionInput"
  | "browserWhisper"
  | "webvttOff"
  | "languageNotEnglish"
  | "localWhisperOnly"
  | "briefNeedsAudio"
  | "needsSubtitles"
  | "linkOnly"
  | "accurateOnlyForFdd"
  | "restSpeakerLabelsNeedWebvtt";

type Flag =
  | "exportWebVtt"
  | "labelSpeakers"
  | "generateBrief"
  | "keepMediaInfo"
  | "useSubtitlesWhenAvailable"
  | "keepSrt"
  | "keepDownloadedVideo"
  | "keepDownloadedAudio";

export type Reason = {
  field: Flag | "briefModelProfile";
  requested: boolean | string;
  effective: boolean | string;
  reasonCode: ReasonCode;
};

export type EffectiveSettings = Pick<AppSettings, Flag> & {
  briefModelProfile: BriefModelProfile;
  reasons: Reason[];
};

type Block = ReasonCode | null;

/** Speaker labels (REST only, `small.en-tdrz`) are English-only; never enable them for other languages. */
export function speakersAllowedForLanguage(language: string | null | undefined): boolean {
  return (language ?? "").trim().toLowerCase() === "en";
}

/** Mirrors Rust `label_speakers_effective`. */
export function labelSpeakersEffective(
  exportWebVtt: boolean,
  labelSpeakers: boolean,
  language: string | null | undefined,
): boolean {
  return Boolean(exportWebVtt && labelSpeakers && speakersAllowedForLanguage(language));
}

export function effectiveSettings(saved: AppSettings, source: SourceKind): EffectiveSettings {
  const reasons: Reason[] = [];
  /** Turn a requested flag off when `block` names why. */
  const gate = (field: Flag, block: Block): boolean => {
    if (!saved[field] || !block) return saved[field];
    reasons.push({ field, requested: true, effective: false, reasonCode: block });
    return false;
  };
  const ocr: Block = source === "vision" ? "visionInput" : null;
  const transcriptPairOnly: Block =
    ocr ?? (saved.transcriptionMode === "browserWhisper" ? "browserWhisper" : null);

  const exportWebVtt = gate("exportWebVtt", ocr);

  let labelsBlocked: Block = transcriptPairOnly;
  if (!labelsBlocked) {
    if (!saved.exportWebVtt) labelsBlocked = "webvttOff";
    else if (saved.transcriptionMode !== "localWhisper") labelsBlocked = "localWhisperOnly";
    else if (!speakersAllowedForLanguage(saved.language)) labelsBlocked = "languageNotEnglish";
  }
  const labelSpeakers = gate("labelSpeakers", labelsBlocked);

  const generateBrief = gate("generateBrief", transcriptPairOnly);
  const keepMediaInfo = gate("keepMediaInfo", transcriptPairOnly);

  // A saved Brief turns the shortcut off even where Brief itself does not run.
  const subsBlocked: Block =
    ocr ?? (source === "file" ? "linkOnly" : saved.generateBrief ? "briefNeedsAudio" : null);
  const useSubtitlesWhenAvailable = gate("useSubtitlesWhenAvailable", subsBlocked);
  const keepSrt = gate(
    "keepSrt",
    source === "url" ? (useSubtitlesWhenAvailable ? null : "needsSubtitles") : subsBlocked,
  );

  const keepDownloadedVideo = gate(
    "keepDownloadedVideo",
    ocr ?? (source === "file" ? "linkOnly" : null),
  );
  const keepDownloadedAudio = gate("keepDownloadedAudio", ocr);

  let briefModelProfile = saved.briefModelProfile;
  if (briefModelProfile === "accurate" && saved.briefDocMode !== "fdd") {
    briefModelProfile = "fast";
    reasons.push({
      field: "briefModelProfile",
      requested: "accurate",
      effective: "fast",
      reasonCode: "accurateOnlyForFdd",
    });
  }

  return {
    exportWebVtt,
    labelSpeakers,
    generateBrief,
    keepMediaInfo,
    useSubtitlesWhenAvailable,
    keepSrt,
    keepDownloadedVideo,
    keepDownloadedAudio,
    briefModelProfile,
    reasons,
  };
}

export type RestOutputOptions = { exportWebVtt?: boolean; labelSpeakers?: boolean };

/** What the Rust REST handler does with these two request options. */
export function applyRestOutputOptions(
  saved: AppSettings,
  options: RestOutputOptions,
): { settings: AppSettings; forced: Reason | null } {
  const settings = { ...saved, ...options };
  if (options.labelSpeakers !== true || settings.exportWebVtt) {
    return { settings, forced: null };
  }
  return {
    settings: { ...settings, exportWebVtt: true },
    forced: {
      field: "exportWebVtt",
      requested: false,
      effective: true,
      reasonCode: "restSpeakerLabelsNeedWebvtt",
    },
  };
}

/** The VTT quick toggle: what gets saved. Off also drops what needs WebVTT. */
export function quickToggleWebVtt(saved: AppSettings): AppSettings {
  if (!saved.exportWebVtt) return { ...saved, exportWebVtt: true };
  return {
    ...saved,
    exportWebVtt: false,
    labelSpeakers: false,
    generateBrief: false,
  };
}

/** The Brief quick toggle: what gets saved, or `null` to ask about privacy first. */
export function quickToggleBrief(saved: AppSettings): AppSettings | null {
  if (saved.generateBrief) return { ...saved, generateBrief: false };
  if (!saved.briefProviderPrivacyAcknowledged) return null;
  return { ...saved, generateBrief: true, exportWebVtt: true };
}

export function confirmBriefPrivacy(saved: AppSettings): AppSettings {
  return {
    ...saved,
    generateBrief: true,
    briefProviderPrivacyAcknowledged: true,
    exportWebVtt: true,
  };
}
