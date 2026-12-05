/**
 * The quiet lines beside a field of the settings screen (card 103): why it
 * cannot work (card 78), what it costs, and where the data goes.
 */
import type en from "../../locales/en/settings.json";
import { serviceLabel } from "../../lib/addInput";
import { isBrowserWhisperModelSafe } from "../../lib/browserWhisper";
import { briefServiceReady, isLocalAddress, isPlainHttpExternal } from "../../lib/briefService";
import { effectiveSettings } from "../../lib/effectiveSettings";
import type { SettingKey } from "../../lib/settingsFocus";
import type { AppSettings, SecretSlot } from "../../types/settings";

type Words = typeof en;

export type NoteKey =
  | `screen.reason.${keyof Words["screen"]["reason"]}`
  | `screen.later.${keyof Words["screen"]["later"]}`
  | `screen.paid.${keyof Words["screen"]["paid"]}`
  | "brief.address_local"
  | "brief.address_external"
  | "brief.key_plain_http"
  | "transcription.browser_warn"
  | "browser_whisper.large_model_clamped";

export type Note = {
  key: NoteKey;
  warn?: boolean;
  /** The field that solves it. */
  go?: SettingKey;
  /** Who gets the data. */
  name?: string;
};

/** Switches whose reason comes straight from `effectiveSettings`. */
const SWITCHES = [
  "useSubtitlesWhenAvailable",
  "keepSrt",
  "keepMediaInfo",
  "labelSpeakers",
  "diarizeSpeakers",
  "generateBrief",
] as const;

type Reason = keyof Words["screen"]["reason"];

const SOLVED_IN: Partial<Record<Reason, SettingKey>> = {
  recognitionNeedsKey: "apiKey",
  webvttOff: "exportWebVtt",
  languageNotEnglish: "language",
  localWhisperOnly: "transcriptionMode",
  diarizeReplacesSpeakerLabels: "diarizeSpeakers",
  diarizeNeedsToken: "hfToken",
  diarizeNeedsPython: "diarizePythonPath",
  briefNeedsAudio: "generateBrief",
  briefSavedOn: "generateBrief",
  needsSubtitles: "useSubtitlesWhenAvailable",
  summaryNeedsService: "briefProvider",
  summaryNeedsKey: "geminiApiKey",
  visionNeedsKey: "geminiApiKey",
  summaryNeedsAddress: "briefBaseUrl",
};

const reason = (code: Reason): Note => ({
  key: `screen.reason.${code}`,
  warn: true,
  go: SOLVED_IN[code],
});

/** A secret that is empty and not merely unreadable at the moment. */
const missing = (s: AppSettings, slot: SecretSlot & ("apiKey" | "geminiApiKey")) =>
  !s[slot].trim() && !s.unreadSecrets?.includes(slot);

/** Why the switch would not work for a link if it were on. */
function blocked(s: AppSettings, field: (typeof SWITCHES)[number]): Note[] {
  const found = effectiveSettings({ ...s, [field]: true }, "url").reasons.find(
    (r) => r.field === field,
  );
  const code = found?.reasonCode;
  // `visionInput`, `linkOnly` and the REST rule are about one input, not a setting.
  if (!code || code === "visionInput" || code === "linkOnly") return [];
  if (code === "restSpeakerLabelsNeedWebvtt") return [];
  if (code === "diarizeNeedsToken" && s.unreadSecrets?.includes("hfToken")) return [];
  // A saved "on" stops the subtitles even where no summary comes out of it.
  if (code === "briefNeedsAudio" && !summariesMade(s)) return [reason("briefSavedOn")];
  return [reason(code)];
}

const summariesMade = (s: AppSettings) =>
  effectiveSettings(s, "url").generateBrief && briefServiceReady(s);

/** What the summary service lacks: a warning only while summaries are on. */
function summaryService(s: AppSettings): Note[] {
  const lacks = (now: Reason, later: keyof Words["screen"]["later"]): Note[] => [
    s.generateBrief ? reason(now) : { key: `screen.later.${later}`, go: SOLVED_IN[now] },
  ];
  if (s.briefProvider === "none") return lacks("summaryNeedsService", "summaryService");
  if (s.briefProvider === "gemini") {
    return missing(s, "geminiApiKey") ? lacks("summaryNeedsKey", "summaryKey") : [];
  }
  return briefServiceReady(s) ? [] : lacks("summaryNeedsAddress", "summaryAddress");
}

/** What a summary sends away, to whom, and where the sound goes. */
function summarySends(s: AppSettings): Note[] {
  const own = s.briefProvider === "openaiCompatible";
  const outside =
    s.briefProvider === "gemini" ||
    (own && s.briefBaseUrl.trim() !== "" && !isLocalAddress(s.briefBaseUrl));
  if (!outside) return [];
  const name = own ? serviceLabel(s.briefBaseUrl).name : "Google Gemini";
  const notes: Note[] = [{ key: "screen.paid.summary", name }];
  if (s.transcriptionMode === "httpApi" && !isLocalAddress(s.apiBaseUrl)) {
    notes.push({ key: "screen.paid.summary_audio", name: serviceLabel(s.apiBaseUrl).name });
  }
  return notes;
}

export function settingNotes(s: AppSettings, key: SettingKey): Note[] {
  const notes: Note[] = [];
  const toggle = SWITCHES.find((f) => f === key);
  if (toggle) notes.push(...blocked(s, toggle));
  switch (key) {
    case "transcriptionMode":
      // Where the sound goes is the hint of the field itself.
      if (s.transcriptionMode === "httpApi" && missing(s, "apiKey")) {
        notes.push(reason("recognitionNeedsKey"));
      }
      if (s.transcriptionMode === "browserWhisper") {
        notes.push({ key: "transcription.browser_warn", warn: true });
      }
      break;
    case "whisperModel":
      if (s.transcriptionMode === "browserWhisper" && !isBrowserWhisperModelSafe(s.whisperModel)) {
        notes.push({ key: "browser_whisper.large_model_clamped", warn: true });
      }
      break;
    case "generateBrief":
      notes.push(...summaryService(s), ...summarySends(s));
      break;
    case "visionMode":
      if (s.visionMode !== "gemini") break;
      if (missing(s, "geminiApiKey")) notes.push(reason("visionNeedsKey"));
      notes.push({ key: "screen.paid.images" });
      break;
    case "briefDocMode":
      if (
        s.briefProvider === "gemini" &&
        effectiveSettings(s, "file").reasons.some((r) => r.reasonCode === "accurateOnlyForFdd")
      ) {
        notes.push(reason("accurateOnlyForFdd"));
      }
      break;
    case "briefBaseUrl":
      if (s.briefBaseUrl.trim()) {
        notes.push({
          key: isLocalAddress(s.briefBaseUrl) ? "brief.address_local" : "brief.address_external",
        });
      }
      if (s.briefApiKey.trim() && isPlainHttpExternal(s.briefBaseUrl)) {
        notes.push({ key: "brief.key_plain_http", warn: true });
      }
      break;
  }
  return notes;
}
