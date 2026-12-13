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

/** `name` is read first; `host` is where it really goes, when the name hides it. */
export type ServiceLabel = { name: string; host: string | null };

/** The name a person knows a service by, with its real host and port. */
export function serviceLabel(address: string): ServiceLabel {
  const text = address.trim();
  try {
    const url = new URL(text.includes("://") ? text : `https://${text}`);
    const known = SERVICES.find(([pattern]) => pattern.test(url.hostname))?.[1];
    if (known) return { name: known, host: url.host };
    return { name: url.host || text, host: null };
  } catch {
    return { name: text, host: null };
  }
}

/** Where Gemini lives (`send_consent.rs::GEMINI_HOST`). */
const GEMINI = "generativelanguage.googleapis.com";

const PICTURES = /\.(jpe?g|png|gif|webp|bmp|tiff?|pdf)$/i;

/** A source text is read from, not heard. */
export const isImageOrDocument = (source: string) => PICTURES.test(source) || /\.docx$/i.test(source);

/** A link is downloaded and heard, whatever it ends with (`vision.rs::is_vision_input`). */
const isLink = (source: string) => /^https?:\/\//i.test(source.trim()) || LINK.test(source);

export type SendLine =
  | { key: "audioStays" | "summaryStays" }
  | { key: "audioGoes" | "imagesGo" | "summaryGoes"; to: ServiceLabel };

/** What leaves this computer when the button is pressed, and to whom. */
export function sendLines(
  settings: AppSettings,
  sources: readonly string[],
  summary: boolean,
): SendLine[] {
  const lines: SendLine[] = [];
  // Picture and document files have no sound to send.
  const heard = sources.length === 0 || sources.some((s) => isLink(s) || !isImageOrDocument(s));
  if (settings.transcriptionMode !== "httpApi" || isLocalAddress(settings.apiBaseUrl)) {
    lines.push({ key: "audioStays" });
  } else if (heard) {
    lines.push({ key: "audioGoes", to: serviceLabel(settings.apiBaseUrl) });
  }
  if (settings.visionMode === "gemini" && sources.some((s) => !isLink(s) && PICTURES.test(s))) {
    lines.push({ key: "imagesGo", to: serviceLabel(GEMINI) });
  }
  if (summary) {
    const own = settings.briefProvider === "openaiCompatible";
    if (own && isLocalAddress(settings.briefBaseUrl)) lines.push({ key: "summaryStays" });
    else {
      lines.push({
        key: "summaryGoes",
        to: serviceLabel(own ? settings.briefBaseUrl : GEMINI),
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
