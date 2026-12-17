/**
 * Card 161: the two old ways to tell speakers apart (tinydiarize in the window, pyannote
 * with Python and a Hugging Face token) are gone from the window. The REST API keeps
 * `labelSpeakers` until 4.0, so that one field stays in the settings, without a control.
 */
import { describe, expect, it } from "vitest";
import { SETTINGS_CATALOG, SETTINGS_GROUPS } from "./lib/settingsCatalog";
import { defaultAppSettings } from "./types/settings";
import screen from "./components/shell/SettingsScreen.tsx?raw";
import notes from "./components/shell/settingNotes.ts?raw";
import effective from "./lib/effectiveSettings.ts?raw";
import catalogSource from "./lib/settingsCatalog.ts?raw";
import types from "./types/settings.ts?raw";

type Tree = { [key: string]: string | Tree };
const everyLocale = import.meta.glob<Tree>("./locales/*/*.json", { eager: true, import: "default" });
const LANGS = ["en", "ru", "uk", "de", "es", "fr", "pl", "pt"];

const REMOVED_FIELDS = [
  "diarizeSpeakers",
  "hfToken",
  "diarizePythonPath",
  "diarizeScriptPath",
  "diarizeFailPolicy",
];

function flat(tree: Tree, prefix = "", out: Array<[string, string]> = []): Array<[string, string]> {
  for (const [key, value] of Object.entries(tree)) {
    const path = prefix ? `${prefix}.${key}` : key;
    if (typeof value === "string") out.push([path, value]);
    else flat(value, path, out);
  }
  return out;
}

describe("the settings of the window", () => {
  it("have none of the fields of the removed methods, and no group for them", () => {
    for (const field of REMOVED_FIELDS) {
      expect(field in SETTINGS_CATALOG).toBe(false);
      expect(field in defaultAppSettings).toBe(false);
    }
    expect([...SETTINGS_GROUPS]).not.toContain("speakers");
  });

  it("keep labelSpeakers for the REST API, with no control in the window", () => {
    expect("labelSpeakers" in defaultAppSettings).toBe(true);
    expect(SETTINGS_CATALOG.labelSpeakers.level).toBe("fileOnly");
    expect(SETTINGS_CATALOG.labelSpeakers.visible(defaultAppSettings)).toBe(false);
  });

  it("have no source line about the removed methods", () => {
    for (const source of [screen, notes, effective, catalogSource, types]) {
      expect(source).not.toMatch(/diarizeSpeakers|hfToken|diarizePythonPath|diarizeScriptPath|diarizeFailPolicy|DiarizeFailPolicy/);
      expect(source).not.toMatch(/diarizeNeeds|diarizeReplaces/);
    }
  });
});

describe.each(LANGS)("the words of the window (%s)", (lang) => {
  const files = Object.entries(everyLocale).filter(([file]) => file.startsWith(`./locales/${lang}/`));

  it("name no pyannote, Python, Hugging Face token or tinydiarize", () => {
    expect(files.length).toBeGreaterThan(5);
    const found: string[] = [];
    for (const [file, tree] of files) {
      for (const [key, text] of flat(tree)) {
        // `pyannote` stays only as the licence line of the new, local speaker separation.
        if (/pyannote|python|hugging ?face|huggingface\.co|tinydiarize|run_diarize|tdrz/i.test(text)) {
          found.push(`${file} ${key}`);
        }
      }
    }
    expect(found).toEqual([]);
  });

  it("have no key of the removed settings", () => {
    const found: string[] = [];
    for (const [file, tree] of files) {
      for (const [key] of flat(tree)) {
        if (/diarize|hf_token|hfToken|label_speakers|english_speakers|group\.speakers$/i.test(key)) {
          // `components.group.speakers` is the local speaker separation of card 156.
          if (key === "components.group.speakers") continue;
          found.push(`${file} ${key}`);
        }
      }
    }
    expect(found).toEqual([]);
  });
});
