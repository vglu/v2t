/** Card 202: the remembered choices about the result live in the settings, once. */
import { describe, expect, it } from "vitest";
import { defaultAppSettings, type AppSettings } from "../types/settings";
import { SETTINGS_CATALOG } from "./settingsCatalog";
import {
  SAVE_CHOICE_FIELDS,
  modeOf,
  saveChoiceOf,
  withMode,
  withSaveChoice,
} from "./resultPreferences";

const base: AppSettings = { ...defaultAppSettings };

describe("the mode of adding", () => {
  it("is read from generateBrief", () => {
    expect(modeOf({ ...base, generateBrief: false })).toBe("text");
    expect(modeOf({ ...base, generateBrief: true })).toBe("summary");
  });

  it("is written to generateBrief and nothing else", () => {
    const summary = withMode(base, "summary");
    expect(summary).toEqual({ ...base, generateBrief: true });
    expect(withMode(summary, "text")).toEqual({ ...base, generateBrief: false });
  });

  it("returns the same object when nothing changes, so nothing is saved", () => {
    expect(withMode(base, "text")).toBe(base);
  });

  it("is restored from what was saved", () => {
    // What the file holds after a restart is read back as the same mode.
    const reloaded: AppSettings = JSON.parse(JSON.stringify(withMode(base, "summary")));
    expect(modeOf(reloaded)).toBe("summary");
  });
});

describe("what to save", () => {
  it("is one object: the text always, the rest from the settings", () => {
    const saved: AppSettings = {
      ...base,
      exportWebVtt: true,
      keepDownloadedVideo: true,
      keepDownloadedAudio: false,
      keepMediaInfo: true,
      generateBrief: true,
    };
    expect(saveChoiceOf(saved)).toEqual({
      txt: true,
      vtt: true,
      video: true,
      audio: false,
      info: true,
      brief: true,
    });
  });

  it("writes a change into the same settings fields the Settings screen shows", () => {
    for (const [id, field] of Object.entries(SAVE_CHOICE_FIELDS)) {
      const on = withSaveChoice(base, { [id]: true });
      expect(on[field as keyof AppSettings], id).toBe(true);
      expect(saveChoiceOf(on)[id as keyof ReturnType<typeof saveChoiceOf>], id).toBe(true);
    }
  });

  it("names only fields that Settings has as switches", () => {
    for (const field of Object.values(SAVE_CHOICE_FIELDS)) {
      expect(SETTINGS_CATALOG[field].control, field).toBe("toggle");
      expect(SETTINGS_CATALOG[field].level, field).not.toBe("removed");
    }
  });

  it("cannot turn the text off", () => {
    expect(saveChoiceOf(withSaveChoice(base, { txt: false })).txt).toBe(true);
  });
});
