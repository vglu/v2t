/** Card 101: one dictionary of errors. The lists of codes are read from the sources. */
import { describe, expect, it } from "vitest";
import enCommon from "../locales/en/common.json";
import enQueue from "../locales/en/queue.json";
import enShell from "../locales/en/shell.json";
import ruCommon from "../locales/ru/common.json";
import ruQueue from "../locales/ru/queue.json";
import ruShell from "../locales/ru/shell.json";
import ukCommon from "../locales/uk/common.json";
import ukQueue from "../locales/uk/queue.json";
import ukShell from "../locales/uk/shell.json";
import queueTypes from "./queueLifecycle/types.ts?raw";
import readiness from "./queueLifecycle/readiness.ts?raw";
import recordTypes from "../types/queue.ts?raw";
import {
  classifyError,
  DOWNLOAD_KIND_CODE,
  ERROR_CATALOG,
  ERROR_CODES,
  errorTextKeys,
  isNoSpeech,
  KEPT_FACTS,
  MISSING_CODE,
  NOT_ERRORS,
  OUTCOME_CODE,
  redactSecrets,
  REFUSAL_CODE,
  SUMMARY_REASON_CODE,
  GPU_FALLBACK_MARK,
} from "./errorCatalog";

const rust = import.meta.glob("../../src-tauri/src/**/*.rs", {
  query: "?raw",
  import: "default",
  eager: true,
}) as Record<string, string>;
const product = Object.entries(rust)
  .filter(([file]) => !/_tests?\.rs$/.test(file))
  .map(([, text]) => text)
  .join("\n");

const locales = {
  en: { shell: enShell, common: enCommon, queue: enQueue },
  ru: { shell: ruShell, common: ruCommon, queue: ruQueue },
  uk: { shell: ukShell, common: ukCommon, queue: ukQueue },
} as const;

const word = (language: keyof typeof locales, key: string): unknown => {
  const [ns, path] = key.split(":");
  return path
    .split(".")
    .reduce<unknown>(
      (at, part) => (at as Record<string, unknown> | undefined)?.[part],
      locales[language][ns as "shell"],
    );
};

/** The quoted members of `type Name = "a" | "b";`. */
const union = (source: string, name: string) => {
  const body = new RegExp(`type ${name} =([^;]+);`).exec(source)?.[1] ?? "";
  return [...body.matchAll(/"(\w+)"/g)].map((m) => m[1]);
};

describe("every code has words and one action", () => {
  it.each(ERROR_CODES)("%s in en, ru and uk", (code) => {
    expect(ERROR_CATALOG[code].action).toBeTruthy();
    for (const facts of KEPT_FACTS) {
      const keys = errorTextKeys(code, facts);
      for (const language of ["en", "ru", "uk"] as const) {
        for (const key of [keys.what, keys.kept, keys.button, keys.hint]) {
          const text = word(language, key);
          expect(typeof text === "string" && text.length > 0, `${language} ${key}`).toBe(true);
        }
      }
    }
  });

  it("has no programmer's words in the main text", () => {
    for (const code of ERROR_CODES) {
      for (const facts of KEPT_FACTS) {
        for (const key of Object.values(errorTextKeys(code, facts))) {
          // Card 53 and 54 texts are kept as they were.
          if (!key.startsWith("shell:errors.")) continue;
          for (const language of ["en", "ru", "uk"] as const) {
            expect(String(word(language, key))).not.toMatch(
              /ffmpeg|yt-dlp|whisper|\bmodel\b|\bAPI\b|endpoint|модел|модел/i,
            );
          }
        }
      }
    }
  });
});

describe("every code of the sources is known", () => {
  const known = (code: unknown) => expect(ERROR_CODES).toContain(code);

  it("the download kinds of Rust", () => {
    const labels = [...product.matchAll(/DownloadFailureKind::\w+ => "(\w+)"/g)].map((m) => m[1]);
    expect(labels.length).toBeGreaterThanOrEqual(11);
    for (const label of labels) known(DOWNLOAD_KIND_CODE[label]);
  });

  it("the refusal codes of Rust", () => {
    const found = [...product.matchAll(/"([a-z]+(?:-[a-z0-9]+)+): /g)]
      .map((m) => m[1])
      // Names of programs, not codes.
      .filter((code) => !["yt-dlp", "whisper-cli"].includes(code));
    expect(found.length).toBeGreaterThanOrEqual(10);
    for (const code of found) known(REFUSAL_CODE[code]);
  });

  it("the kinds, reasons and refusals of the queue", () => {
    const kinds = union(recordTypes, "DownloadFailureKind");
    const reasons = union(recordTypes, "SummaryReason");
    const missing = union(readiness, "MissingCode");
    const outcomes = [...(/export type Outcome =([\s\S]+?)};/.exec(queueTypes)?.[1] ?? "")
      .matchAll(/\| "(\w+)"/g)].map((m) => m[1]);
    for (const list of [kinds, reasons, missing, outcomes]) expect(list.length).toBeGreaterThan(1);

    for (const kind of kinds) known(DOWNLOAD_KIND_CODE[kind]);
    for (const [map, list] of [
      [SUMMARY_REASON_CODE, reasons],
      [MISSING_CODE, missing],
      [OUTCOME_CODE, outcomes],
    ] as const) {
      for (const name of list) {
        const code = (map as Record<string, string>)[name];
        if (code === undefined) expect(NOT_ERRORS, name).toContain(name);
        else known(code);
      }
    }
  });
});

/** Texts as the backend writes them, and a piece of the source that proves it. */
const SAMPLES: Array<[string, "acquire" | "transcribe", string, string | null]> = [
  ["ffmpeg not found (settings or folder next to app)", "acquire", "componentMissing", "ffmpeg not found ("],
  ["yt-dlp not found (needed for URLs)", "acquire", "componentMissing", "yt-dlp not found (needed"],
  ["whisper-cli not found. Build whisper.cpp, set path in Settings", "transcribe", "componentMissing", "whisper-cli not found. Build"],
  ["Failed to spawn whisper-cli: %1 is not a valid Win32 application. (os error 193)", "transcribe", "componentBroken", "Failed to spawn whisper-cli"],
  ["yt-dlp --version failed: exit 1", "acquire", "componentBroken", "yt-dlp --version failed"],
  ["Choose output folder in Settings", "acquire", "noOutputFolder", "Choose output folder in Settings"],
  ["File not found: D:\\Video\\a.mp4", "acquire", "fileMissing", "File not found: {}"],
  ["Downloaded media has no audio track. The source may be video-only", "acquire", "noAudio", "has no audio track"],
  ["API key is empty (Settings)", "transcribe", "serviceNotSetUp", "API key is empty (Settings)"],
  ["API base URL is empty (Settings)", "transcribe", "serviceNotSetUp", "API base URL is empty"],
  ["Brief generation failed: Choose the service for Brief / FDD in Settings", "transcribe", "summaryNotSetUp", "Choose the service for Brief / FDD"],
  ["Design document requires a Gemini API key", "transcribe", "summaryNotSetUp", "requires a Gemini API key"],
  ["Transcription API error 401: {\"error\":\"nope\"}", "transcribe", "badKey", "Transcription API error {}"],
  ["Transcription API error 429: insufficient_quota", "transcribe", "serviceQuota", null],
  ["Transcription API error 503: busy", "transcribe", "serviceDown", null],
  ["Gemini error 403 Forbidden: API key not valid", "transcribe", "badKey", "Gemini error {status}"],
  ["Transcription request failed: error sending request", "transcribe", "network", "Transcription request failed"],
  ["yt-dlp failed (exit 1) [other]: ERROR: getaddrinfo failed", "acquire", "network", "yt-dlp failed (exit"],
  ["Failed to write transcript pair: There is not enough space on the disk. (os error 112)", "transcribe", "diskFull", "Failed to write transcript pair"],
  ["Failed to write transcript pair: Access is denied. (os error 5)", "transcribe", "noWriteAccess", null],
  ["Missing acquired artifact / browserPrepared payload", "transcribe", "workFilesGone", null],
  ["yt-dlp stalled (no output for 120s)", "acquire", "siteDown", "yt-dlp stalled (no output for "],
  ["yt-dlp failed (exit 1) [botCheck]: x", "acquire", "botCheck", null],
  ["yt-dlp failed (exit 1) [unavailable]: x", "acquire", "linkUnavailable", null],
  ["HTTP Error 429: Too Many Requests", "acquire", "rateLimited", null],
  ["HTTP 403", "acquire", "siteRefused", null],
  ["transcript-missing: the file of this text is not there", "transcribe", "fileGone", null],
  ["record-original-missing: the original file is not where it was", "transcribe", "fileGone", null],
  ["whisper-cli timed out after 600s", "transcribe", "unknown", "whisper-cli timed out after"],
  ["something nobody has seen", "transcribe", "unknown", null],
  ["", "acquire", "unknown", null],
];

describe("what a failed stage is", () => {
  it.each(SAMPLES)("%s", (detail, stage, code, literal) => {
    expect(classifyError({ detail, stage, kind: "url" }).code).toBe(code);
    if (literal) expect(product).toContain(literal);
  });

  it("names the part to install", () => {
    const part = (detail: string) => classifyError({ detail, stage: "acquire", kind: "url" }).part;
    expect(part("ffmpeg not found (settings or folder next to app)")).toBe("ffmpeg");
    expect(part("yt-dlp not found (needed for URLs)")).toBe("ytdlp");
    expect(part("whisper-cli not found.")).toBe("whisper");
  });

  it("takes the kind the record carries", () => {
    expect(
      classifyError({ detail: "x", stage: "acquire", kind: "url", failureKind: "ipBlocked" }).code,
    ).toBe("ipBlocked");
  });

  it("does not take a site's limit for the transcription service's", () => {
    expect(
      classifyError({ detail: "HTTP Error 403", stage: "transcribe", kind: "url" }).code,
    ).not.toBe("siteRefused");
  });

  it("reads the mark of the fall-back to the processor as Rust writes it", () => {
    expect(product).toContain(GPU_FALLBACK_MARK);
  });
});

describe("no keys and tokens in the details", () => {
  it.each([
    ["key sk-proj-AbC123_def456ghi789 was refused", "sk-proj-AbC123"],
    ["Incorrect API key provided: sk-abc12***wxyz.", "sk-abc12"],
    ["AIza" + "SyD-abcdefghijklmnopqrstuvwxyz12345 not valid", "AIzaSy"],
    ["gsk_abcdefghij1234567890 and hf_abcdefghij1234567890", "abcdefghij1234567890"],
    ["Authorization: Bearer abc.def-ghi_123", "abc.def-ghi_123"],
    ["bearer ZZZsecretZZZ", "ZZZsecretZZZ"],
    ["GET https://a.example/v1?key=SECRET123&alt=json failed", "SECRET123"],
    ["https://a.example/f?id=1&access_token=SECRET456", "SECRET456"],
    ["https://a.example/f?X-Amz-Signature=SECRET789#t", "SECRET789"],
    ["https://bob:hunter2pass@a.example/x", "hunter2pass"],
    ['{"api_key": "plainsecretvalue"}', "plainsecretvalue"],
    ["x-goog-api-key: plainsecretvalue", "plainsecretvalue"],
  ])("%s", (text, secret) => {
    expect(redactSecrets(text)).not.toContain(secret);
  });

  it("leaves the rest, paths with the user's name included", () => {
    const text =
      "task-runner: C:\\Users\\demo\\disk-sk\\a.txt https://youtube.com/watch?v=abc123 HTTP 403";
    expect(redactSecrets(text)).toBe(text);
  });
});

describe("a transcript with no speech", () => {
  it.each(["", "  \r\n ", "[BLANK_AUDIO]", "(music)\n[BLANK_AUDIO] ♪", "... — !"])(
    "is empty: %j",
    (text) => expect(isNoSpeech(text)).toBe(true),
  );
  it.each(["Hello", "Да.", "[SPEAKER_00] ok", "[Music] and then words", "42"])(
    "has speech: %j",
    (text) => expect(isNoSpeech(text)).toBe(false),
  );
});
