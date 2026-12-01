import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { ReadinessPanel } from "./ReadinessPanel";

describe("ReadinessPanel", () => {
  it("explains that only links need yt-dlp when local files are ready", () => {
    render(
      <ReadinessPanel
        report={{
          ffmpegFound: true, ffmpegPath: "/bin/ffmpeg",
          ytDlpFound: false, ytDlpPath: null,
          whisperCliFound: false, whisperCliPath: null, whisperModelReady: false,
        }}
        documentsPath={null}
        settings={{
          outputDir: "/out", apiKey: "", transcriptionMode: "browserWhisper", whisperCliPath: null,
        }}
        onOpenPreferences={() => {}}
      />,
    );
    expect(screen.getByText("Local files are ready")).toBeInTheDocument();
    expect(screen.getByText("Install yt-dlp to process links. Local files can start now.")).toBeInTheDocument();
  });

  it("shows unknown message when report is null", () => {
    render(
      <ReadinessPanel
        report={null}
        documentsPath={null}
        settings={{
          outputDir: null,
          apiKey: "",
          transcriptionMode: "httpApi",
          whisperCliPath: null,
        }}
        onOpenPreferences={() => {}}
      />,
    );
    expect(screen.getByTestId("deps-unknown")).toBeInTheDocument();
  });

  it("shows ok when both tools found", () => {
    render(
      <ReadinessPanel
        report={{
          ffmpegFound: true,
          ffmpegPath: "/bin/ffmpeg",
          ytDlpFound: true,
          ytDlpPath: "/bin/yt-dlp",
          whisperCliFound: false,
          whisperCliPath: null,
          whisperModelReady: false,
        }}
        documentsPath={null}
        settings={{
          outputDir: "/out",
          apiKey: "sk-test",
          transcriptionMode: "httpApi",
          whisperCliPath: null,
        }}
        onOpenPreferences={() => {}}
      />,
    );
    expect(screen.getByTestId("deps-status")).toHaveClass("deps-ok");
    expect(screen.getByTestId("ffmpeg-status")).toHaveTextContent("ok");
    expect(screen.getByTestId("ytdlp-status")).toHaveTextContent("ok");
  });

  it("calls onOpenPreferences with Fix target when button clicked", async () => {
    const user = userEvent.setup();
    const fn = vi.fn();
    render(
      <ReadinessPanel
        report={{
          ffmpegFound: false,
          ffmpegPath: null,
          ytDlpFound: true,
          ytDlpPath: "/bin/yt-dlp",
          whisperCliFound: false,
          whisperCliPath: null,
          whisperModelReady: false,
        }}
        documentsPath={null}
        settings={{
          outputDir: null,
          apiKey: "",
          transcriptionMode: "httpApi",
          whisperCliPath: null,
        }}
        onOpenPreferences={fn}
      />,
    );
    expect(screen.getByTestId("readiness-tool-hint")).toBeInTheDocument();
    await user.click(screen.getByTestId("readiness-open-settings"));
    expect(fn).toHaveBeenCalledOnce();
    expect(fn).toHaveBeenCalledWith({
      depth: "essentials",
      focus: "output-dir",
    });
  });

  it("Fix targets Advanced ffmpeg when output is set but ffmpeg missing", async () => {
    const user = userEvent.setup();
    const fn = vi.fn();
    render(
      <ReadinessPanel
        report={{
          ffmpegFound: false,
          ffmpegPath: null,
          ytDlpFound: true,
          ytDlpPath: "/bin/yt-dlp",
          whisperCliFound: false,
          whisperCliPath: null,
          whisperModelReady: false,
        }}
        documentsPath={null}
        settings={{
          outputDir: "/out",
          apiKey: "sk",
          transcriptionMode: "httpApi",
          whisperCliPath: null,
        }}
        onOpenPreferences={fn}
      />,
    );
    await user.click(screen.getByTestId("readiness-open-settings"));
    expect(fn).toHaveBeenCalledWith({ depth: "advanced", focus: "ffmpeg" });
  });
});
