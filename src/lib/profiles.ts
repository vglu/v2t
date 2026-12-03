import type { AppSettings, ProfileId } from "../types/settings";

export type { ProfileId };

export const NAMED_PROFILES: Exclude<ProfileId, "custom">[] = [
  "simple",
  "quality",
  "power",
];

/** Fields owned by presets. Keys, paths, output folder, tokens and the online
 * service (address and model) are never touched: the saved key belongs to that
 * service and must not be sent to another one. */
export type PresetSlice = Pick<
  AppSettings,
  | "exportWebVtt"
  | "labelSpeakers"
  | "useSubtitlesWhenAvailable"
  | "keepSrt"
  | "keepDownloadedVideo"
  | "keepDownloadedAudio"
  | "keepMediaInfo"
  | "deleteAudioAfter"
  | "downloadedAudioFormat"
  | "whisperModel"
  | "recursiveFolderScan"
  | "cookiesFromBrowser"
  | "whisperAcceleration"
  | "visionMode"
  | "geminiFreeTier"
>;

function sliceFrom(s: AppSettings): PresetSlice {
  return {
    exportWebVtt: s.exportWebVtt,
    labelSpeakers: s.labelSpeakers,
    useSubtitlesWhenAvailable: s.useSubtitlesWhenAvailable,
    keepSrt: s.keepSrt,
    keepDownloadedVideo: s.keepDownloadedVideo,
    keepDownloadedAudio: s.keepDownloadedAudio,
    keepMediaInfo: s.keepMediaInfo,
    deleteAudioAfter: s.deleteAudioAfter,
    downloadedAudioFormat: s.downloadedAudioFormat,
    whisperModel: s.whisperModel,
    recursiveFolderScan: s.recursiveFolderScan,
    cookiesFromBrowser: s.cookiesFromBrowser,
    whisperAcceleration: s.whisperAcceleration,
    visionMode: s.visionMode,
    geminiFreeTier: s.geminiFreeTier,
  };
}

const PRESETS: Record<Exclude<ProfileId, "custom">, PresetSlice> = {
  simple: {
    exportWebVtt: false,
    labelSpeakers: false,
    useSubtitlesWhenAvailable: true,
    keepSrt: false,
    keepDownloadedVideo: false,
    keepDownloadedAudio: false,
    keepMediaInfo: false,
    deleteAudioAfter: true,
    downloadedAudioFormat: "original",
    whisperModel: "base",
    recursiveFolderScan: false,
    cookiesFromBrowser: "auto",
    whisperAcceleration: "auto",
    visionMode: "disabled",
    geminiFreeTier: true,
  },
  quality: {
    exportWebVtt: true,
    labelSpeakers: false,
    useSubtitlesWhenAvailable: false,
    keepSrt: false,
    keepDownloadedVideo: false,
    keepDownloadedAudio: true,
    keepMediaInfo: false,
    deleteAudioAfter: true,
    downloadedAudioFormat: "m4a",
    whisperModel: "large-v3",
    recursiveFolderScan: false,
    cookiesFromBrowser: "auto",
    whisperAcceleration: "auto",
    visionMode: "disabled",
    geminiFreeTier: true,
  },
  power: {
    exportWebVtt: true,
    labelSpeakers: false,
    useSubtitlesWhenAvailable: true,
    keepSrt: true,
    keepDownloadedVideo: true,
    keepDownloadedAudio: true,
    keepMediaInfo: false,
    deleteAudioAfter: true,
    downloadedAudioFormat: "m4a",
    whisperModel: "large-v3",
    recursiveFolderScan: true,
    cookiesFromBrowser: "auto",
    whisperAcceleration: "auto",
    visionMode: "disabled",
    geminiFreeTier: true,
  },
};

export function presetSlice(id: Exclude<ProfileId, "custom">): PresetSlice {
  return { ...PRESETS[id] };
}

export function matchesPreset(
  settings: AppSettings,
  id: Exclude<ProfileId, "custom">,
): boolean {
  const a = sliceFrom(settings);
  const b = PRESETS[id];
  // A new installation starts as Simple with a larger model (`new_install` in
  // `settings.rs`); that alone does not make it Custom.
  if (id === "simple" && a.whisperModel === "large-v3-turbo") a.whisperModel = b.whisperModel;
  return (Object.keys(b) as (keyof PresetSlice)[]).every((k) => a[k] === b[k]);
}

/** Apply a named preset. Preserves keys, online service address and model, paths,
 * output dir, mode, language, REST token. */
export function applyPreset(
  settings: AppSettings,
  id: Exclude<ProfileId, "custom">,
): AppSettings {
  const next: AppSettings = {
    ...settings,
    ...PRESETS[id],
    profileId: id,
  };
  // Power may enable REST later via UI; never force-enable here (security).
  if (id === "simple") {
    next.apiServer = { ...settings.apiServer, enabled: false };
    next.labelSpeakers = false;
  }
  return next;
}

/** If profileId is a named preset but fields diverged → `custom`. */
export function reconcileProfileId(settings: AppSettings): AppSettings {
  const id = settings.profileId;
  if (id === "custom") return settings;
  if (id === "simple" || id === "quality" || id === "power") {
    if (matchesPreset(settings, id)) return settings;
    return { ...settings, profileId: "custom" };
  }
  return { ...settings, profileId: "custom" };
}

export function isSimpleSurface(profileId: ProfileId): boolean {
  return profileId === "simple";
}

export function parseProfileId(raw: unknown): ProfileId {
  if (raw === "simple" || raw === "quality" || raw === "power" || raw === "custom") {
    return raw;
  }
  return "custom";
}
