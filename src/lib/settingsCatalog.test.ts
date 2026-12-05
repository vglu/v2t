// Card 82: the settings catalogue is data; these tests keep it complete and plain.
import { describe, expect, it } from "vitest";
import en from "../locales/en/settings.json";
import ru from "../locales/ru/settings.json";
import uk from "../locales/uk/settings.json";
import { defaultAppSettings, type AppSettings } from "../types/settings";
import {
  REMOVED_CONTROLS,
  SETTINGS_CATALOG,
  SETTINGS_GROUPS,
  type CatalogEntry,
} from "./settingsCatalog";

/** Optional fields of `AppSettings` that the defaults do not carry. The type makes
 * the build fail when an optional field is added or renamed. */
type OptionalKey = {
  [K in keyof AppSettings]-?: undefined extends AppSettings[K] ? K : never;
}[keyof AppSettings];
const OPTIONAL: Record<OptionalKey, true> = {
  unreadSecrets: true,
  cookiesProfile: true,
  cookiesAutoNotice: true,
  redoExisting: true,
};

const FIELDS = [...new Set([...Object.keys(defaultAppSettings), ...Object.keys(OPTIONAL)])];
const entries = Object.entries(SETTINGS_CATALOG) as [string, CatalogEntry][];
const entry = (key: keyof AppSettings): CatalogEntry => SETTINGS_CATALOG[key];
const shown = entries.filter(([, e]) => e.level === "simple" || e.level === "advanced");
const LOCALES = { en, ru, uk };

/** Every label/hint key a visible record names, nested parts included. */
const textKeys = (e: CatalogEntry) =>
  [e, ...Object.values(e.parts ?? {})].flatMap((x) => [x.labelKey, x.hintKey]);

function text(tree: unknown, key: string | undefined): string {
  let node = tree;
  for (const part of (key ?? "").split(".")) {
    node = (node as Record<string, unknown> | undefined)?.[part];
  }
  return typeof node === "string" ? node : "";
}

const withSettings = (patch: Partial<AppSettings>): AppSettings => ({
  ...defaultAppSettings,
  ...patch,
});
const visible = (key: keyof AppSettings, patch: Partial<AppSettings> = {}) =>
  entry(key).visible(withSettings(patch));

describe("card 82: settings catalogue", () => {
  it("has a record for every field of AppSettings", () => {
    expect(FIELDS.filter((key) => !(key in SETTINGS_CATALOG))).toEqual([]);
  });

  it("has no record for a field AppSettings does not have", () => {
    expect(Object.keys(SETTINGS_CATALOG).filter((key) => !FIELDS.includes(key))).toEqual([]);
  });

  it("describes every nested field of apiServer", () => {
    expect(Object.keys(entry("apiServer").parts ?? {}).sort()).toEqual(
      Object.keys(defaultAppSettings.apiServer).sort(),
    );
  });

  it("uses only the named groups", () => {
    expect(entries.filter(([, e]) => !SETTINGS_GROUPS.includes(e.group))).toEqual([]);
  });

  it.each(Object.entries(LOCALES))("has a label and a hint in %s for what is shown", (_, tree) => {
    expect(shown.length).toBeGreaterThan(0);
    const missing = shown.flatMap(([key, e]) =>
      textKeys(e)
        .filter((k) => !text(tree, k).trim())
        .map((k) => `${key}: ${k}`),
    );
    expect(missing).toEqual([]);
  });

  it("keeps the simple level to exactly the agreed settings", () => {
    const simple = entries.filter(([, e]) => e.level === "simple").map(([key]) => key);
    expect(simple.sort()).toEqual(
      [
        "outputDir",
        "language",
        "uiSkin",
        "uiTheme",
        "uiLanguage",
        "briefProvider",
        "cookiesFromBrowser",
        "copyWithTimestamps",
      ].sort(),
    );
  });

  it("uses no ffmpeg, model, chunk or API in the texts of the simple level", () => {
    const banned = /ffmpeg|model|chunk|api|модел|чанк/i;
    const bad = entries
      .filter(([, e]) => e.level === "simple")
      .flatMap(([, e]) => textKeys(e))
      .flatMap((k) =>
        Object.entries(LOCALES)
          .filter(([, tree]) => !text(tree, k) || banned.test(text(tree, k)))
          .map(([lang, tree]) => `${lang} ${k}: ${text(tree, k)}`),
      );
    expect(bad).toEqual([]);
  });

  it("names the replacement and the decision for everything removed", () => {
    const removed = [
      ...entries.filter(([, e]) => e.level === "removed").map(([, e]) => e),
      ...REMOVED_CONTROLS,
    ];
    expect(removed.length).toBeGreaterThan(0);
    expect(removed.filter((e) => !e.replacedBy?.trim() || !e.decision?.trim())).toEqual([]);
  });

  it("covers functions 32, 56, 58, 85 and 119", () => {
    const decisions = [...entries.map(([, e]) => e.decision), ...REMOVED_CONTROLS.map((c) => c.decision)];
    for (const number of [32, 56, 58, 85, 119]) {
      expect(decisions.some((d) => d?.includes(`№ ${number}`))).toBe(true);
    }
    expect(entry("deleteAudioAfter").level).toBe("removed");
    expect(entry("geminiFreeTier").level).toBe("removed");
  });

  it("keeps functions 122 and 124 on the advanced level", () => {
    expect(entry("briefModelProfile").level).toBe("advanced");
    expect(entry("briefModelAccurate").level).toBe("advanced");
  });

  it("never shows what is removed or kept in the file only", () => {
    const bad = entries
      .filter(([, e]) => e.level === "removed" || e.level === "fileOnly")
      .filter(([, e]) => e.visible(defaultAppSettings));
    expect(bad.map(([key]) => key)).toEqual([]);
  });
});

describe("card 82: visibility", () => {
  it("shows the fields of the chosen summary service only", () => {
    for (const key of ["briefDocMode", "briefFailPolicy", "briefCropParticipantPanel"] as const) {
      expect(visible(key, { briefProvider: "none" })).toBe(false);
      expect(visible(key, { briefProvider: "gemini" })).toBe(true);
      expect(visible(key, { briefProvider: "openaiCompatible" })).toBe(true);
    }
    for (const key of ["briefBaseUrl", "briefOpenaiModel", "briefApiKey", "briefPartChars"] as const) {
      expect(visible(key, { briefProvider: "gemini" })).toBe(false);
      expect(visible(key, { briefProvider: "openaiCompatible" })).toBe(true);
    }
    expect(visible("briefModel", { briefProvider: "gemini" })).toBe(true);
    expect(visible("briefModel", { briefProvider: "openaiCompatible" })).toBe(false);
  });

  it("offers the accurate profile for FDD only", () => {
    const gemini = { briefProvider: "gemini" } as const;
    expect(visible("briefModelProfile", { ...gemini, briefDocMode: "brief" })).toBe(false);
    expect(visible("briefModelProfile", { ...gemini, briefDocMode: "fdd" })).toBe(true);
    const accurate = { ...gemini, briefModelProfile: "accurate" } as const;
    expect(visible("briefModelAccurate", { ...accurate, briefDocMode: "brief" })).toBe(false);
    expect(visible("briefModelAccurate", { ...accurate, briefDocMode: "fdd" })).toBe(true);
  });

  it("asks for the Google key when summaries or images need it", () => {
    expect(visible("geminiApiKey", { briefProvider: "none", visionMode: "disabled" })).toBe(false);
    expect(visible("geminiApiKey", { briefProvider: "gemini", visionMode: "disabled" })).toBe(true);
    expect(visible("geminiApiKey", { briefProvider: "none", visionMode: "gemini" })).toBe(true);
    expect(visible("geminiModel", { visionMode: "disabled" })).toBe(false);
    expect(visible("geminiModel", { visionMode: "gemini" })).toBe(true);
  });

  it("follows the recognition mode", () => {
    for (const key of ["apiBaseUrl", "apiModel", "apiKey"] as const) {
      expect(visible(key, { transcriptionMode: "httpApi" })).toBe(true);
      expect(visible(key, { transcriptionMode: "localWhisper" })).toBe(false);
    }
    for (const key of ["whisperCliPath", "whisperModelsDir", "whisperAcceleration"] as const) {
      expect(visible(key, { transcriptionMode: "localWhisper" })).toBe(true);
      expect(visible(key, { transcriptionMode: "browserWhisper" })).toBe(false);
    }
    expect(visible("whisperModel", { transcriptionMode: "browserWhisper" })).toBe(true);
    expect(visible("whisperModel", { transcriptionMode: "httpApi" })).toBe(false);
    expect(visible("labelSpeakers", { transcriptionMode: "localWhisper" })).toBe(true);
    expect(visible("labelSpeakers", { transcriptionMode: "httpApi" })).toBe(false);
  });

  it("hides what the in-app mode never does", () => {
    const browser = { transcriptionMode: "browserWhisper", useSubtitlesWhenAvailable: false } as const;
    for (const key of ["diarizeSpeakers", "hfToken", "generateBrief", "keepMediaInfo"] as const) {
      expect(visible(key, browser)).toBe(false);
      expect(visible(key, { transcriptionMode: "httpApi" })).toBe(true);
    }
  });

  it("keeps a switch on screen while the user can still make it work", () => {
    const blocked = { exportWebVtt: false, hfToken: "", diarizePythonPath: null, language: "ru" };
    expect(visible("diarizeSpeakers", blocked)).toBe(true);
    expect(visible("hfToken", blocked)).toBe(true);
    expect(visible("labelSpeakers", { ...blocked, transcriptionMode: "localWhisper" })).toBe(true);
  });

  it("shows the diarize failure choice only when diarize runs", () => {
    const ready = { diarizeSpeakers: true, exportWebVtt: true, hfToken: "t", diarizePythonPath: "p" };
    expect(visible("diarizeFailPolicy", ready)).toBe(true);
    expect(visible("diarizeFailPolicy", { ...ready, hfToken: "" })).toBe(false);
  });

  it("shows subtitle details only when subtitles are really taken", () => {
    for (const key of ["subtitlePriorityLangs", "keepSrt"] as const) {
      expect(visible(key, { useSubtitlesWhenAvailable: true })).toBe(true);
      expect(visible(key, { useSubtitlesWhenAvailable: false })).toBe(false);
      expect(visible(key, { useSubtitlesWhenAvailable: true, generateBrief: true })).toBe(false);
    }
  });

  it("shows details of a switched-on choice", () => {
    expect(visible("downloadedAudioFormat", { keepDownloadedAudio: false })).toBe(false);
    expect(visible("downloadedAudioFormat", { keepDownloadedAudio: true })).toBe(true);
    expect(visible("cookiesProfile", { cookiesFromBrowser: "none" })).toBe(false);
    expect(visible("cookiesProfile", { cookiesFromBrowser: "firefox" })).toBe(true);
    const port = entry("apiServer").parts!.port;
    expect(port.visible(defaultAppSettings)).toBe(false);
    expect(
      port.visible(withSettings({ apiServer: { ...defaultAppSettings.apiServer, enabled: true } })),
    ).toBe(true);
  });
});
