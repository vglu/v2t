/** What the add screen understands of the things put into it (card 96). */
import type { StageState } from "../types/queue";
import type { AppSettings } from "../types/settings";
import { isLocalAddress } from "./briefService";
import { isUnsupportedMediaUrl, parseInputLines } from "./queueUtils";

/** With a scheme, or like `youtu.be/abc`. */
const LINK = /^(https?:\/\/\S+|[\p{L}\p{N}-]+(\.[\p{L}\p{N}-]+)+\/\S*)$/iu;

export type DraftLinks = {
  links: string[];
  /** Lines that are no link: they are named and stay in the field. */
  notLinks: string[];
  /** Links nothing can be downloaded from. */
  unsupported: string[];
};

export function readLinks(draft: string): DraftLinks {
  const lines = parseInputLines(draft);
  const links = lines.filter((line) => LINK.test(line));
  return {
    links,
    notLinks: lines.filter((line) => !LINK.test(line)),
    unsupported: links.filter(isUnsupportedMediaUrl),
  };
}

/** A YouTube link that names a playlist: one video in it, or the list itself. */
export function playlistKind(link: string): "videoInList" | "wholeList" | null {
  try {
    const url = new URL(link);
    const host = url.hostname.replace(/^(www|m|music)\./i, "").toLowerCase();
    if ((host !== "youtube.com" && host !== "youtu.be") || !url.searchParams.has("list")) {
      return null;
    }
    const video = host === "youtu.be" ? url.pathname.length > 1 : url.searchParams.has("v");
    return video ? "videoInList" : "wholeList";
  } catch {
    return null;
  }
}

/** The video alone, without the playlist it was opened from. */
export function oneVideo(link: string): string {
  const url = new URL(link);
  for (const name of ["list", "index", "start_radio"]) url.searchParams.delete(name);
  return url.toString();
}

const SERVICES: Array<[RegExp, string]> = [
  [/(^|\.)googleapis\.com$/, "Google"],
  [/(^|\.)openai\.com$/, "OpenAI"],
  [/(^|\.)groq\.com$/, "Groq"],
];

/** The name a person knows a service by; an unknown one keeps its address. */
export function serviceName(address: string): string {
  const text = address.trim();
  let host = text;
  try {
    host = new URL(text.includes("://") ? text : `https://${text}`).hostname;
  } catch {
    return text;
  }
  return SERVICES.find(([pattern]) => pattern.test(host))?.[1] ?? host;
}

const PICTURES = /\.(jpe?g|png|gif|webp|bmp|tiff?|pdf)$/i;

export type SendLine =
  | { key: "audioStays" | "summaryStays" }
  | { key: "audioGoes" | "imagesGo" | "summaryGoes"; to: string };

/** What leaves this computer when the button is pressed, and to whom. */
export function sendLines(
  settings: AppSettings,
  sources: readonly string[],
  summary: boolean,
): SendLine[] {
  const lines: SendLine[] = [];
  if (settings.transcriptionMode === "httpApi" && !isLocalAddress(settings.apiBaseUrl)) {
    lines.push({ key: "audioGoes", to: serviceName(settings.apiBaseUrl) });
  } else {
    lines.push({ key: "audioStays" });
  }
  if (settings.visionMode === "gemini" && sources.some((s) => PICTURES.test(s))) {
    lines.push({ key: "imagesGo", to: "Google" });
  }
  if (summary) {
    const own = settings.briefProvider === "openaiCompatible";
    if (own && isLocalAddress(settings.briefBaseUrl)) lines.push({ key: "summaryStays" });
    else {
      lines.push({
        key: "summaryGoes",
        to: own ? serviceName(settings.briefBaseUrl) : "Google",
      });
    }
  }
  return lines;
}

export type ErrorReason =
  | "forbidden"
  | "rateLimited"
  | "serviceUnavailable"
  | "unavailable"
  | "unsupported"
  | "botCheck";

const BY_TEXT: Array<[RegExp, ErrorReason]> = [
  [/not a bot/i, "botCheck"],
  [/\b429\b|too many requests/i, "rateLimited"],
  [/\b403\b/, "forbidden"],
  [/\b50[234]\b/, "serviceUnavailable"],
  [/\b404\b|private video|video unavailable/i, "unavailable"],
  [/unsupported url/i, "unsupported"],
];

/** The known cause behind the text of a failed stage; null when unknown. */
export function errorReason(stage: StageState): ErrorReason | null {
  const detail = stage.detail ?? "";
  return BY_TEXT.find(([pattern]) => pattern.test(detail))?.[1] ?? null;
}

/** What stops "Get text" from working at all. */
export type Blocker = "ffmpeg" | "ytdlp" | "output" | "apiKey" | "whisper" | "setup";
export type FixTarget = Blocker | "summary";
