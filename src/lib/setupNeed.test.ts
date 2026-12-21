/** Card 205: one source of "what the chosen action still needs". */
import { describe, expect, it } from "vitest";
import { componentsMark, setupNeed } from "./setupNeed";
import { defaultAppSettings, type DependencyReport } from "../types/settings";

const found: DependencyReport = {
  ffmpegFound: true,
  ffmpegPath: "ffmpeg",
  ytDlpFound: true,
  ytDlpPath: "yt-dlp",
  whisperCliFound: true,
  whisperCliPath: "whisper-cli",
  whisperModelReady: true,
};
const settings = { ...defaultAppSettings, outputDir: "C:\\Out", transcriptionMode: "browserWhisper" as const };

describe("setupNeed", () => {
  it("needs nothing when everything is there", () => {
    for (const source of ["link", "file", "folder"] as const) {
      expect(setupNeed({ source }, found, settings)).toBeNull();
    }
  });

  it("asks for yt-dlp only when the source is a link", () => {
    const deps = { ...found, ytDlpFound: false };
    expect(setupNeed({ source: "link" }, deps, settings)).toBe("ytdlp");
    expect(setupNeed({ source: "file" }, deps, settings)).toBeNull();
    expect(setupNeed({ source: "folder" }, deps, settings)).toBeNull();
  });

  it("asks for ffmpeg for a link and for a file alike", () => {
    const deps = { ...found, ffmpegFound: false };
    expect(setupNeed({ source: "link" }, deps, settings)).toBe("ffmpeg");
    expect(setupNeed({ source: "file" }, deps, settings)).toBe("ffmpeg");
  });

  it("keeps the order of what is lacking: setup, ffmpeg, folder, then the way of recognition", () => {
    expect(setupNeed({ source: "file" }, null, settings)).toBe("setup");
    expect(setupNeed({ source: "file" }, found, { ...settings, outputDir: " " })).toBe("output");
    expect(setupNeed({ source: "file" }, found, { ...settings, transcriptionMode: "httpApi", apiKey: "" })).toBe("apiKey");
    expect(setupNeed({ source: "file" }, found, { ...settings, transcriptionMode: "httpApi", apiKey: "k" })).toBeNull();
    expect(
      setupNeed({ source: "file" }, { ...found, whisperModelReady: false }, { ...settings, transcriptionMode: "localWhisper" }),
    ).toBe("whisper");
  });
});

describe("the mark on Components", () => {
  it("shows when a component is missing, also the one that links need", () => {
    expect(componentsMark(found, settings, false)).toBe(false);
    expect(componentsMark({ ...found, ytDlpFound: false }, settings, false)).toBe(true);
    expect(componentsMark({ ...found, ffmpegFound: false }, settings, false)).toBe(true);
    expect(
      componentsMark({ ...found, whisperCliFound: false }, { ...settings, transcriptionMode: "localWhisper" }, false),
    ).toBe(true);
  });

  it("shows for an update, and not for a folder or a key that is lacking", () => {
    expect(componentsMark(found, settings, true)).toBe(true);
    expect(componentsMark(found, { ...settings, outputDir: "" }, false)).toBe(false);
    expect(componentsMark(null, settings, false)).toBe(false);
  });
});
