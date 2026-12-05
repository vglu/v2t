/**
 * Settings catalogue (card 82): every field of `AppSettings` as data. No screen
 * reads it yet (cards 102–104).
 *
 * Levels come from `research/23-function-list.md` and `owner-decisions.md`.
 * Removing a record from the screen never removes the field from the settings
 * file. A removed control may leave the screen only once its replacement works.
 *
 * `visible` answers "does this control mean anything with these settings". A
 * switch that the user can still make work (missing token, WebVTT off) stays on
 * screen; the reason it is off comes from `effectiveSettings`.
 */
import type texts from "../locales/en/settings.json";
import type { ApiServerSettings, AppSettings } from "../types/settings";
import { effectiveSettings } from "./effectiveSettings";

/** `fileOnly`: kept in the file or in memory, no control. */
export type SettingLevel = "simple" | "advanced" | "fileOnly" | "removed";

export const SETTINGS_GROUPS = [
  "result",
  "recognition",
  "summary",
  "download",
  "speakers",
  "images",
  "developer",
  "appearance",
] as const;
export type SettingsGroup = (typeof SETTINGS_GROUPS)[number];

export type SettingControl = "toggle" | "select" | "text" | "path" | "number" | "secret";

export type Visibility = (settings: AppSettings) => boolean;

type TextId = keyof (typeof texts)["catalog"];

export type CatalogText = {
  /** Keys in the `settings` i18n namespace. */
  labelKey?: `catalog.${TextId}.label`;
  hintKey?: `catalog.${TextId}.hint`;
  control: SettingControl;
  visible: Visibility;
};

export type CatalogEntry = CatalogText & {
  key: keyof AppSettings;
  level: SettingLevel;
  group: SettingsGroup;
  /** Only for `removed`. */
  replacedBy?: string;
  decision?: string;
  /** Controls of a field that is an object (`apiServer`). */
  parts?: Record<keyof ApiServerSettings, CatalogText>;
};

const always: Visibility = () => true;
const never: Visibility = () => false;

const texted = (id: TextId) =>
  ({ labelKey: `catalog.${id}.label`, hintKey: `catalog.${id}.hint` }) as const;

type Draft = Omit<CatalogEntry, "key">;

const shown = (
  level: "simple" | "advanced",
  id: TextId,
  group: SettingsGroup,
  control: SettingControl,
  visible: Visibility,
): Draft => ({ level, group, control, visible, ...texted(id) });

const simple = (id: TextId, group: SettingsGroup, control: SettingControl): Draft =>
  shown("simple", id, group, control, always);

const advanced = (
  id: TextId,
  group: SettingsGroup,
  control: SettingControl,
  visible: Visibility = always,
): Draft => shown("advanced", id, group, control, visible);

const fileOnly = (group: SettingsGroup, control: SettingControl): Draft => ({
  level: "fileOnly",
  group,
  control,
  visible: never,
});

const removed = (
  group: SettingsGroup,
  control: SettingControl,
  replacedBy: string,
  decision: string,
): Draft => ({ level: "removed", group, control, visible: never, replacedBy, decision });

// ── Visibility, from the dependency rules of card 78 ────────────────────────

/** Whether the recognition mode lets this switch work once everything the user
 * can fill in or switch on is in place. */
function modeAllows(
  settings: AppSettings,
  field: "diarizeSpeakers" | "labelSpeakers" | "generateBrief" | "keepMediaInfo",
): boolean {
  const ready: AppSettings = {
    ...settings,
    exportWebVtt: true,
    language: "en",
    hfToken: "x",
    diarizePythonPath: "x",
    diarizeSpeakers: false,
    [field]: true,
  };
  return effectiveSettings(ready, "url")[field];
}

const subtitlesTaken: Visibility = (s) => effectiveSettings(s, "url").useSubtitlesWhenAvailable;
const speakersCanRun: Visibility = (s) => modeAllows(s, "diarizeSpeakers");

const onlineRecognition: Visibility = (s) => s.transcriptionMode === "httpApi";
const localRecognition: Visibility = (s) => s.transcriptionMode === "localWhisper";

const summaryChosen: Visibility = (s) => s.briefProvider !== "none";
const geminiSummary: Visibility = (s) => s.briefProvider === "gemini";
const ownSummaryService: Visibility = (s) => s.briefProvider === "openaiCompatible";
const geminiImages: Visibility = (s) => s.visionMode === "gemini";

const restEnabled: Visibility = (s) => s.apiServer.enabled;

// ── The catalogue ───────────────────────────────────────────────────────────

const drafts: Record<keyof AppSettings, Draft> = {
  unreadSecrets: fileOnly("developer", "text"),
  outputDir: simple("outputDir", "result", "path"),
  filenameTemplate: advanced("filenameTemplate", "result", "text"),
  ffmpegPath: advanced("ffmpegPath", "download", "path"),
  ytDlpPath: advanced("ytDlpPath", "download", "path"),
  ytDlpJsRuntimes: advanced("ytDlpJsRuntimes", "download", "text"),
  ytDlpIgnoreConfig: advanced("ytDlpIgnoreConfig", "download", "toggle"),
  cookiesFromBrowser: simple("cookiesFromBrowser", "download", "select"),
  cookiesProfile: advanced(
    "cookiesProfile",
    "download",
    "select",
    (s) => s.cookiesFromBrowser !== "none" && s.cookiesFromBrowser !== "auto",
  ),
  cookiesAutoNotice: fileOnly("download", "toggle"),
  deleteAudioAfter: removed(
    "result",
    "toggle",
    "A note that temporary files are deleted automatically; the field is still read.",
    "owner-decisions.md, № 32",
  ),
  keepDownloadedVideo: advanced("keepDownloadedVideo", "result", "toggle"),
  keepDownloadedAudio: advanced("keepDownloadedAudio", "result", "toggle"),
  keepMediaInfo: advanced(
    "keepMediaInfo",
    "result",
    "toggle",
    // Subtitles write the file even in a mode whose recognition does not.
    (s) => modeAllows(s, "keepMediaInfo") || subtitlesTaken(s),
  ),
  downloadedAudioFormat: advanced(
    "downloadedAudioFormat",
    "result",
    "select",
    (s) => s.keepDownloadedAudio,
  ),
  apiBaseUrl: advanced("apiBaseUrl", "recognition", "text", onlineRecognition),
  apiModel: advanced("apiModel", "recognition", "text", onlineRecognition),
  apiKey: advanced("apiKey", "recognition", "secret", onlineRecognition),
  language: simple("language", "recognition", "select"),
  recursiveFolderScan: advanced("recursiveFolderScan", "result", "toggle"),
  onboardingCompleted: fileOnly("developer", "toggle"),
  profileId: removed(
    "result",
    "select",
    "Two scenarios and quick result switches; the single settings stay and saved values are not changed.",
    "owner-decisions.md, № 129",
  ),
  transcriptionMode: advanced("transcriptionMode", "recognition", "select"),
  whisperCliPath: advanced("whisperCliPath", "recognition", "path", localRecognition),
  whisperModelsDir: advanced("whisperModelsDir", "recognition", "path", localRecognition),
  whisperModel: advanced(
    "whisperModel",
    "recognition",
    "select",
    (s) => s.transcriptionMode !== "httpApi",
  ),
  whisperAcceleration: advanced("whisperAcceleration", "recognition", "select", localRecognition),
  useSubtitlesWhenAvailable: advanced("useSubtitlesWhenAvailable", "download", "toggle"),
  subtitlePriorityLangs: advanced("subtitlePriorityLangs", "download", "text", subtitlesTaken),
  keepSrt: advanced("keepSrt", "result", "toggle", subtitlesTaken),
  exportWebVtt: advanced("exportWebVtt", "result", "toggle"),
  labelSpeakers: advanced("labelSpeakers", "speakers", "toggle", (s) =>
    modeAllows(s, "labelSpeakers"),
  ),
  diarizeSpeakers: advanced("diarizeSpeakers", "speakers", "toggle", speakersCanRun),
  hfToken: advanced("hfToken", "speakers", "secret", speakersCanRun),
  diarizePythonPath: advanced("diarizePythonPath", "speakers", "path", speakersCanRun),
  diarizeScriptPath: advanced("diarizeScriptPath", "speakers", "path", speakersCanRun),
  diarizeFailPolicy: advanced(
    "diarizeFailPolicy",
    "speakers",
    "select",
    (s) => effectiveSettings(s, "url").diarizeSpeakers,
  ),
  uiLanguage: simple("uiLanguage", "appearance", "select"),
  uiTheme: simple("uiTheme", "appearance", "select"),
  uiSkin: simple("uiSkin", "appearance", "select"),
  copyWithTimestamps: simple("copyWithTimestamps", "result", "toggle"),
  apiServer: {
    ...advanced("apiServer", "developer", "toggle"),
    parts: {
      enabled: { ...texted("apiServerEnabled"), control: "toggle", visible: always },
      port: { ...texted("apiServerPort"), control: "number", visible: restEnabled },
      bearerToken: { ...texted("apiServerToken"), control: "secret", visible: restEnabled },
      webhookAllowedHosts: {
        ...texted("apiServerWebhookHosts"),
        control: "text",
        visible: restEnabled,
      },
      allowedFolders: {
        ...texted("apiServerAllowedFolders"),
        control: "text",
        visible: restEnabled,
      },
    },
  },
  visionMode: advanced("visionMode", "images", "select"),
  geminiModel: advanced("geminiModel", "images", "select", geminiImages),
  // One key for summaries and images; it sits with summaries (research/23, № 116).
  geminiApiKey: advanced(
    "geminiApiKey",
    "summary",
    "secret",
    (s) => geminiSummary(s) || geminiImages(s),
  ),
  geminiFreeTier: removed(
    "images",
    "toggle",
    "A clear error with the next step when the service limit is exceeded.",
    "owner-decisions.md, № 119",
  ),
  downloadMinIntervalMs: advanced("downloadMinIntervalMs", "download", "number"),
  downloadJitterMs: advanced("downloadJitterMs", "download", "number"),
  downloadMaxAttempts: fileOnly("download", "number"),
  downloadBackoffBaseMs: fileOnly("download", "number"),
  downloadBackoffMaxMs: fileOnly("download", "number"),
  downloadCooldownMs: fileOnly("download", "number"),
  acquireConcurrency: fileOnly("download", "number"),
  transcribeConcurrency: fileOnly("recognition", "number"),
  maxPendingArtifacts: fileOnly("download", "number"),
  maxPendingArtifactsMb: fileOnly("download", "number"),
  generateBrief: advanced(
    "generateBrief",
    "summary",
    "toggle",
    // A saved "on" stays visible even with no service, so it can be turned off.
    (s) => modeAllows(s, "generateBrief") && (summaryChosen(s) || s.generateBrief),
  ),
  briefDocMode: advanced("briefDocMode", "summary", "select", summaryChosen),
  briefModel: advanced("briefModel", "summary", "text", geminiSummary),
  briefProviderPrivacyAcknowledged: fileOnly("summary", "toggle"),
  redoExisting: fileOnly("result", "toggle"),
  briefFailPolicy: advanced("briefFailPolicy", "summary", "select", summaryChosen),
  briefModelProfile: advanced(
    "briefModelProfile",
    "summary",
    "select",
    (s) =>
      geminiSummary(s) &&
      effectiveSettings({ ...s, briefModelProfile: "accurate" }, "file").briefModelProfile ===
        "accurate",
  ),
  briefModelAccurate: advanced(
    "briefModelAccurate",
    "summary",
    "text",
    (s) => geminiSummary(s) && effectiveSettings(s, "file").briefModelProfile === "accurate",
  ),
  briefCropParticipantPanel: advanced(
    "briefCropParticipantPanel",
    "summary",
    "toggle",
    summaryChosen,
  ),
  briefProvider: simple("briefProvider", "summary", "select"),
  briefBaseUrl: advanced("briefBaseUrl", "summary", "text", ownSummaryService),
  briefOpenaiModel: advanced("briefOpenaiModel", "summary", "text", ownSummaryService),
  briefApiKey: advanced("briefApiKey", "summary", "secret", ownSummaryService),
  briefPartChars: advanced("briefPartChars", "summary", "number", ownSummaryService),
};

export const SETTINGS_CATALOG = Object.fromEntries(
  Object.entries(drafts).map(([key, draft]) => [key, { key, ...draft }]),
) as Record<keyof AppSettings, CatalogEntry>;

/** Removed by the owner and not a field of `AppSettings`. */
export const REMOVED_CONTROLS: ReadonlyArray<{
  id: string;
  replacedBy: string;
  decision: string;
}> = [
  {
    id: "brokenLinksPath",
    replacedBy:
      "The file goes to the results folder; the save button stays, shows where it saved and opens the folder.",
    decision: "owner-decisions.md, № 56",
  },
  {
    id: "logDownloadPercentToggle",
    replacedBy:
      "Progress in percent is shown on the item itself; the on-screen log has no percent lines.",
    decision: "owner-decisions.md, № 58",
  },
  {
    id: "jsRuntimeChips",
    replacedBy:
      "What yt-dlp needs is installed by the app; the ytDlpJsRuntimes field stays on the advanced level.",
    decision: "owner-decisions.md, № 85",
  },
];
