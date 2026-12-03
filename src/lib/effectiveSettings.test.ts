import { describe, expect, it } from "vitest";
import table from "../types/effective-settings.cases.json";
import { defaultAppSettings, type AppSettings } from "../types/settings";
import {
  applyRestOutputOptions,
  confirmBriefPrivacy,
  effectiveSettings,
  quickToggleBrief,
  quickToggleWebVtt,
  type Reason,
  type RestOutputOptions,
  type SourceKind,
} from "./effectiveSettings";

const FIELDS = [
  "exportWebVtt",
  "labelSpeakers",
  "diarizeSpeakers",
  "generateBrief",
  "keepMediaInfo",
  "useSubtitlesWhenAvailable",
  "keepSrt",
  "keepDownloadedVideo",
  "keepDownloadedAudio",
  "briefModelProfile",
] as const;

type Case = {
  name: string;
  settings: object;
  rest?: RestOutputOptions;
  source: string;
  reasons: Reason[];
};

function settingsFrom(overrides: object): AppSettings {
  return { ...defaultAppSettings, ...table.base, ...overrides } as AppSettings;
}

describe("card 78: shared case table", () => {
  it.each(table.cases as Case[])("$name", (c) => {
    let settings = settingsFrom(c.settings);
    let forced: Reason | null = null;
    if (c.rest) {
      ({ settings, forced } = applyRestOutputOptions(settings, c.rest));
    }

    // What was asked for, with each listed change laid over it.
    const expected: Record<string, unknown> = {};
    for (const field of FIELDS) expected[field] = settings[field];
    const restForced = c.reasons.find((r) => r.reasonCode === "restSpeakerLabelsNeedWebvtt");
    if (restForced) expected.exportWebVtt = restForced.requested;
    for (const r of c.reasons) expected[r.field] = r.effective;
    expected.reasons = c.reasons;

    const got = effectiveSettings(settings, c.source as SourceKind);
    if (forced) got.reasons = [forced, ...got.reasons];
    expect(got).toEqual(expected);
  });
});

describe("card 78: what the window saves", () => {
  const actions = { quickToggleWebVtt, quickToggleBrief, confirmBriefPrivacy };

  it.each(table.windowActions)("$name", (c) => {
    const saved = settingsFrom(c.settings);
    const next = actions[c.action as keyof typeof actions](saved);
    expect(next).toEqual(c.changes === null ? null : { ...saved, ...c.changes });
  });
});
