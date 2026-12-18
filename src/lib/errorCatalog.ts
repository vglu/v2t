/**
 * The one dictionary of errors (card 101): which code a failure is, what the
 * screen says about it and what its one button does. No words of its own: only
 * the keys of the translations.
 */
import type { DownloadFailureKind, QueueJobKind, SummaryReason } from "../types/queue";

export type ErrorAction =
  | "retry"
  | "settings"
  | "install"
  | "chooseFolder"
  | "addAgain"
  | "openLink"
  | "anotherLanguage"
  | "reload";

/** "warning" and "notice" are yellow: nothing failed outright. */
type Entry = {
  action: ErrorAction;
  tone?: "warning" | "notice";
  /** "Retry" stands next to the button: it is the second half of the way out. */
  retryBeside?: boolean;
  /** Texts that already exist elsewhere and say the same. */
  keys?: Partial<ErrorTextKeys>;
};

export const ERROR_CATALOG = {
  network: { action: "retry" },
  diskFull: { action: "retry" },
  noWriteAccess: { action: "chooseFolder" },
  noOutputFolder: { action: "chooseFolder" },
  componentMissing: { action: "install" },
  componentBroken: { action: "install" },
  downloaderOutdated: { action: "settings" },
  noJsRuntime: { action: "install" },
  gpuFallback: { action: "settings", tone: "notice" },
  linkUnavailable: { action: "openLink" },
  linkUnsupported: { action: "addAgain" },
  siteRefused: { action: "retry" },
  siteDown: { action: "retry" },
  ipBlocked: { action: "retry" },
  rateLimited: { action: "retry" },
  botCheck: { action: "retry" },
  signInRequired: { action: "retry" },
  browserSignIn: { action: "settings" },
  noSpeech: {
    action: "anotherLanguage",
    tone: "warning",
    keys: { kept: "shell:errors.noSpeech.kept" },
  },
  noAudio: { action: "addAgain" },
  badKey: { action: "settings", retryBeside: true },
  serviceNotSetUp: { action: "settings", retryBeside: true },
  summaryNotSetUp: { action: "settings", retryBeside: true },
  serviceQuota: { action: "retry" },
  serviceDown: { action: "retry" },
  fileMissing: { action: "addAgain" },
  fileGone: {
    action: "anotherLanguage",
    keys: { what: "shell:result.problem.missing", button: "shell:record.redo" },
  },
  resultUnreadable: { action: "retry", keys: { what: "shell:result.problem.failed" } },
  workFilesGone: { action: "retry" },
  recordNotFound: { action: "retry" },
  recordsUnavailable: { action: "retry" },
  releaseFailed: { action: "retry", keys: { what: "queue:error.release_failed" } },
  settingsUnread: {
    action: "reload",
    keys: {
      what: "common:settings_load.error_title",
      kept: "common:settings_load.error_body",
      button: "common:settings_load.retry",
    },
  },
  queueUnread: {
    action: "reload",
    keys: {
      what: "queue:load_error.title",
      kept: "queue:load_error.body",
      button: "queue:load_error.retry",
    },
  },
  unknown: { action: "retry", keys: { what: "shell:record.error_title" } },
} satisfies Record<string, Entry>;

export type ErrorCode = keyof typeof ERROR_CATALOG;
export const ERROR_CODES = Object.keys(ERROR_CATALOG) as ErrorCode[];

export const errorEntry = (code: ErrorCode): Entry => ERROR_CATALOG[code];

/** What is left of the work on a record, for the "what is kept" sentence. */
export const KEPT_FACTS = ["text", "work", "link", "file"] as const;
export type KeptFact = (typeof KEPT_FACTS)[number];

export type ErrorTextKeys = { what: string; kept: string; button: string; hint: string };

export function errorTextKeys(code: ErrorCode, kept: KeptFact): ErrorTextKeys {
  const entry = errorEntry(code);
  return {
    what: `shell:errors.${code}.what`,
    kept: `shell:errors.kept.${kept}`,
    button: `shell:errors.button.${entry.action}`,
    hint: `shell:errors.${code}.hint`,
    ...entry.keys,
  };
}

/** `DownloadFailureKind::label()` of Rust. */
export const DOWNLOAD_KIND_CODE: Record<string, ErrorCode> = {
  rateLimited: "rateLimited",
  ipBlocked: "ipBlocked",
  serviceUnavailable: "siteDown",
  forbidden: "siteRefused",
  unsupported: "linkUnsupported",
  unavailable: "linkUnavailable",
  extractorStale: "downloaderOutdated",
  noJsRuntime: "noJsRuntime",
  cookieStore: "browserSignIn",
  botCheck: "botCheck",
  signInRequired: "signInRequired",
  stalled: "siteDown",
  other: "unknown",
} satisfies Record<DownloadFailureKind | "botCheck", ErrorCode>;

/** The codes Rust puts in front of a refusal to show a file. */
export const REFUSAL_CODE: Record<string, ErrorCode> = {
  "record-not-found": "recordNotFound",
  // Not shown: the screen of the record is then the text alone (card 151).
  "record-no-media": "fileGone",
  "record-original-missing": "fileGone",
  // Card 152; said by the screen of the record in its own words.
  "record-copy-failed": "unknown",
  "record-different-file": "fileGone",
  "record-not-media": "fileGone",
  "record-no-original": "fileGone",
  // Card 154; the editor of the record says it in its own words.
  "record-revision-conflict": "unknown",
  "record-op-invalid": "unknown",
  // Card 149; the export menu of the record says each in its own words.
  "export-would-replace-result": "unknown",
  "record-no-timings": "unknown",
  // Card 165; the export menu, the records block of the settings and the record's
  // screen say each in their own words.
  "record-empty-text": "unknown",
  "records-queue-unreadable": "unknown",
  "record-audio-failed": "unknown",
  "record-audio-not-link": "unknown",
  "export-failed": "unknown",
  // Card 166; the strip of key frames says each in its own words.
  "record-no-video": "unknown",
  "record-frames-failed": "unknown",
  // Card 160; the result bar says it in its own words.
  "update-no-file": "unknown",
  // Card 156; the panel of the speakers says each in its own words.
  "speakers-no-audio": "unknown",
  "speakers-not-installed": "unknown",
  "speakers-busy": "unknown",
  "speakers-cancelled": "unknown",
  "speakers-no-speech": "unknown",
  "speakers-failed": "unknown",
  // Card 158; the speakers list says each in its own words.
  "split-too-few": "unknown",
  "split-one-voice": "unknown",
  "records-unavailable": "recordsUnavailable",
  "transcript-missing": "fileGone",
  "transcript-too-large": "resultUnreadable",
  "transcript-not-utf8": "resultUnreadable",
  "transcript-outside": "resultUnreadable",
  "transcript-path-too-long": "resultUnreadable",
  "brief-missing": "fileGone",
  "brief-too-large": "resultUnreadable",
  "brief-not-readable": "resultUnreadable",
  "brief-outside": "resultUnreadable",
  "brief-path-too-long": "resultUnreadable",
};

export const SUMMARY_REASON_CODE: Partial<Record<SummaryReason, ErrorCode>> = {
  transcript: "resultUnreadable",
  key: "badKey",
  limit: "serviceQuota",
  network: "network",
  other: "unknown",
};

export const MISSING_CODE: Record<string, ErrorCode> = { ytDlpMissing: "componentMissing" };

export const OUTCOME_CODE: Record<string, ErrorCode> = { releaseFailed: "releaseFailed" };

/** Names that are a state or a refused press, not a failure. */
export const NOT_ERRORS: readonly string[] = [
  "consent",
  "summaryNotConfigured",
  "running",
  "busy",
  "notAllowed",
  "nothingToRun",
  "notLoaded",
  "notConfirmed",
];

/** In the progress line of Rust when the graphics card is given up on. */
export const GPU_FALLBACK_MARK = "falling back to CPU";

export type Component = "ffmpeg" | "ytdlp" | "whisper";
/** A component of the manifest, or the one this build cannot download (whisper-cli). */
export type ComponentName = "yt-dlp" | "deno" | "ffmpeg" | "whisper-cli";
export type Failure = {
  code: ErrorCode;
  part?: Component;
  /** Told by a code of the program, never guessed from its words (card 116). */
  component?: ComponentName;
  /** The copy that ran is one a download would not replace. */
  origin?: "bundled" | "own";
};

/** `component_fault.rs` of Rust: the code stands at the end of the error. */
const COMPONENT_CODE =
  /\[(componentMissing|componentBroken|componentBundled|componentOwn):(yt-dlp|deno|ffmpeg|whisper-cli)\]\s*$/;
const ORIGIN: Partial<Record<string, "bundled" | "own">> = {
  componentBundled: "bundled",
  componentOwn: "own",
};
const PART: Record<ComponentName, Component> = {
  "yt-dlp": "ytdlp",
  deno: "ytdlp",
  ffmpeg: "ffmpeg",
  "whisper-cli": "whisper",
};
const SOLVED_BY: Partial<Record<ErrorCode, ComponentName>> = {
  downloaderOutdated: "yt-dlp",
  noJsRuntime: "deno",
};

const MISSING_PART =
  /(ffmpeg|ffprobe|yt-dlp|deno|whisper-cli)( \([^)]*\))? not found|Failed to spawn [\w-]+:.*os error [23]\b|Missing whisper VAD|Speaker labels require model|not found inside/i;
const BROKEN_PART =
  /Failed to spawn|--version failed|not a valid (Win32 )?application|os error (193|216)\b/i;

function componentOf(detail: string): Component {
  if (/ffmpeg|ffprobe/i.test(detail)) return "ffmpeg";
  return /yt-dlp|deno/i.test(detail) ? "ytdlp" : "whisper";
}

/** Read in this order: the first that fits is the answer. */
const BY_TEXT: Array<[RegExp, ErrorCode]> = [
  [/No space left|not enough space|os error (112|28)\b|disk (is )?full|ENOSPC/i, "diskFull"],
  [/Access is denied|Permission denied|os error (5|13)\b|EACCES|read-only file system/i, "noWriteAccess"],
  [/Choose output folder|Output folder is not set/i, "noOutputFolder"],
  [/File not found:|No such file|os error 2\b/i, "fileMissing"],
  [/no audio track|empty codec name/i, "noAudio"],
  [/Missing acquired artifact/i, "workFilesGone"],
  [/Choose the service for Brief|requires a Gemini API key/i, "summaryNotSetUp"],
  [/API (key|base URL) is empty/i, "serviceNotSetUp"],
  [/(Transcription API|Gemini) error (401|403)|API[ _]key not valid|invalid[ _]api[ _]key|Incorrect API key/i, "badKey"],
  [/(Transcription API|Gemini) error (402|429)|insufficient_quota|RESOURCE_EXHAUSTED|\bquota\b/i, "serviceQuota"],
  [/(Transcription API|Gemini) error 5\d\d/i, "serviceDown"],
  // Our own time limit for a program on this computer is not the network's fault.
  [/whisper-cli timed out/i, "unknown"],
  [/yt-dlp stalled/i, "siteDown"],
  [/(Transcription|Gemini) request failed|error sending request|getaddrinfo|name resolution|dns error|connection (refused|reset|closed|timed out)|os error (10060|10061|11001)\b|network is unreachable|Download HTTP|^GET .* HTTP/i, "network"],
];

/** The words of a site that turned a download away, without a kind in them. */
const SITE: Array<[RegExp, ErrorCode]> = [
  [/not a bot/i, "botCheck"],
  [/\b429\b|too many requests/i, "rateLimited"],
  [/\b403\b/, "siteRefused"],
  [/\b50[234]\b/, "siteDown"],
  [/\b404\b|private video|video unavailable/i, "linkUnavailable"],
  [/unsupported url/i, "linkUnsupported"],
];

export function classifyError({
  detail = "",
  stage,
  kind,
  failureKind,
}: {
  detail?: string;
  stage: "acquire" | "transcribe";
  kind: QueueJobKind;
  failureKind?: DownloadFailureKind;
}): Failure {
  const refusal = /^([a-z]+(?:-[a-z0-9]+)+):/.exec(detail)?.[1];
  if (refusal && REFUSAL_CODE[refusal]) return { code: REFUSAL_CODE[refusal] };

  const coded = COMPONENT_CODE.exec(detail);
  if (coded) {
    const component = coded[2] as ComponentName;
    const origin = ORIGIN[coded[1]];
    const code = origin ? "componentBroken" : (coded[1] as ErrorCode);
    return { code, part: PART[component], component, ...(origin && { origin }) };
  }

  const label = /yt-dlp failed \(exit -?\d+\) \[(\w+)\]/.exec(detail)?.[1];
  const told = DOWNLOAD_KIND_CODE[label ?? failureKind ?? "other"];
  if (told && told !== "unknown") {
    return SOLVED_BY[told] ? { code: told, component: SOLVED_BY[told] } : { code: told };
  }

  if (MISSING_PART.test(detail)) return { code: "componentMissing", part: componentOf(detail) };
  if (BROKEN_PART.test(detail)) return { code: "componentBroken", part: componentOf(detail) };
  const found = BY_TEXT.find(([pattern]) => pattern.test(detail))?.[1];
  if (found) return { code: found };
  if (stage === "acquire" && kind === "url") {
    const site = SITE.find(([pattern]) => pattern.test(detail))?.[1];
    if (site) return { code: site };
  }
  return { code: "unknown" };
}

const HIDDEN = "[hidden]";
const SECRET_NAME = "[\\w.-]*(?:key|token|secret|passw(?:or)?d|signature|credential|session)";

const SECRETS: Array<[RegExp, string]> = [
  [/\b(sk|gsk|hf|ghp|gho|ghs|github_pat|xai)[-_][\w*-]{6,}/g, HIDDEN],
  [/\bAIza[\w-]{10,}/g, HIDDEN],
  [/\b(Bearer|Basic)\s+[^\s"',;]+/gi, `$1 ${HIDDEN}`],
  // A name and password in front of the host.
  [/(\b[a-z][a-z0-9+.-]*:\/\/)[^/\s"'@]+@/gi, `$1${HIDDEN}@`],
  [new RegExp(`([?&](?:${SECRET_NAME}|sig|lsig|auth|pwd)=)[^&#\\s"']+`, "gi"), `$1${HIDDEN}`],
  // "api_key": "…" and x-goog-api-key: …
  [
    new RegExp(
      `((?:api[_-]?key|token|secret|password|authorization)["']?\\s*[:=]\\s*["']?)(?!Bearer\\b|Basic\\b|\\[hidden)[^\\s"',;&}]{6,}`,
      "gi",
    ),
    `$1${HIDDEN}`,
  ],
];

/** The text of a program with keys and tokens taken out, for showing and logs. */
export const redactSecrets = (text: string): string =>
  SECRETS.reduce((out, [pattern, to]) => out.replace(pattern, to), text);

/** Whether a transcript holds no words: empty, or only the marks of silence. */
export function isNoSpeech(text: string): boolean {
  const words = text.replace(/[[(]\s*(blank_audio|silence|music|noise|inaudible|музыка|музика|тишина|тиша)\s*[\])]/gi, "");
  return !/[\p{L}\p{N}]/u.test(words);
}
