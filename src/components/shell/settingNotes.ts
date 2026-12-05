/**
 * The quiet lines beside a field of the settings screen (card 103): why it
 * cannot work (card 78), what it costs, and where the data goes.
 */
import type en from "../../locales/en/settings.json";
import { isBrowserWhisperModelSafe } from "../../lib/browserWhisper";
import { briefServiceReady, isLocalAddress, isPlainHttpExternal } from "../../lib/briefService";
import { effectiveSettings } from "../../lib/effectiveSettings";
import type { SettingKey } from "../../lib/settingsFocus";
import type { AppSettings, SecretSlot } from "../../types/settings";

type Words = typeof en;

export type NoteKey =
  | `screen.reason.${keyof Words["screen"]["reason"]}`
  | `screen.paid.${keyof Words["screen"]["paid"]}`
  | "brief.address_local"
  | "brief.address_external"
  | "brief.key_plain_http"
  | "transcription.browser_warn"
  | "browser_whisper.large_model_clamped";

export type Note = { key: NoteKey; warn?: boolean };

/** Switches whose reason comes straight from `effectiveSettings`. */
const SWITCHES = [
  "useSubtitlesWhenAvailable",
  "keepSrt",
  "keepMediaInfo",
  "labelSpeakers",
  "diarizeSpeakers",
  "generateBrief",
] as const;

const reason = (code: keyof Words["screen"]["reason"]): Note => ({
  key: `screen.reason.${code}`,
  warn: true,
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
  return [reason(code)];
}

function summaryService(s: AppSettings): Note[] {
  if (s.briefProvider === "none") return [reason("summaryNeedsService")];
  if (s.briefProvider === "gemini") {
    return missing(s, "geminiApiKey") ? [reason("summaryNeedsKey")] : [];
  }
  return briefServiceReady(s) ? [] : [reason("summaryNeedsAddress")];
}

export function settingNotes(s: AppSettings, key: SettingKey): Note[] {
  const notes: Note[] = [];
  const toggle = SWITCHES.find((f) => f === key);
  if (toggle) notes.push(...blocked(s, toggle));
  switch (key) {
    case "transcriptionMode":
      if (s.transcriptionMode === "httpApi") {
        if (missing(s, "apiKey")) notes.push(reason("recognitionNeedsKey"));
        if (!isLocalAddress(s.apiBaseUrl)) notes.push({ key: "screen.paid.recognition" });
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
    case "generateBrief": {
      notes.push(...summaryService(s));
      const outside =
        s.briefProvider === "gemini" ||
        (s.briefProvider === "openaiCompatible" &&
          s.briefBaseUrl.trim() !== "" &&
          !isLocalAddress(s.briefBaseUrl));
      if (outside) notes.push({ key: "screen.paid.summary" });
      break;
    }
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
