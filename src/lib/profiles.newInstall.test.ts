// Card 79: a new installation starts with a larger model than the Simple preset
// names, and is still the Simple surface.
import { describe, expect, it } from "vitest";
import { presetSlice, reconcileProfileId } from "./profiles";
import { defaultAppSettings, type AppSettings } from "../types/settings";

const newInstall: AppSettings = {
  ...defaultAppSettings,
  ...presetSlice("simple"),
  profileId: "simple",
  transcriptionMode: "localWhisper",
  whisperModel: "large-v3-turbo",
};

describe("Simple preset on a new installation", () => {
  it("is not turned into Custom by the default model", () => {
    expect(reconcileProfileId(newInstall).profileId).toBe("simple");
  });

  it("still becomes Custom with another model", () => {
    expect(reconcileProfileId({ ...newInstall, whisperModel: "small" }).profileId).toBe("custom");
  });
});

describe("settings of 3.0", () => {
  it("have interface defaults", () => {
    expect(defaultAppSettings).toMatchObject({
      uiTheme: "system",
      uiSkin: "auto",
      copyWithTimestamps: false,
    });
  });
});
