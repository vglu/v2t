import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { QueuePanel } from "./QueuePanel";
import { openRecord } from "../test/records";

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent: async () => () => {},
  }),
}));

vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: vi.fn().mockResolvedValue(null),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn().mockResolvedValue(() => {}),
}));

vi.mock("@tauri-apps/plugin-opener", () => ({
  revealItemInDir: vi.fn().mockResolvedValue(undefined),
  openPath: vi.fn().mockResolvedValue(undefined),
}));

vi.mock("../lib/browserWhisper", () => ({
  transcribeBrowserTracks: vi.fn(),
}));

/** The stored rows; `load_ui_queue_state` adds that their files are on disk. */
const { loadUiQueue } = vi.hoisted(() => ({ loadUiQueue: vi.fn() }));

vi.mock("../lib/invokeSafe", async () => ({
  loadUiQueueState: vi.fn(async () => {
    const { storedState } = await import("../lib/queueLifecycle/testPorts");
    const { status, items } = await loadUiQueue();
    return { status, ...storedState<{ id: string }>(items) };
  }),
  scanMediaFolder: vi.fn().mockResolvedValue(null),
  expandMediaPaths: vi.fn().mockResolvedValue(null),
  cancelQueueJob: vi.fn().mockResolvedValue(undefined),
  sessionLogAppendUi: vi.fn().mockResolvedValue(undefined),
  openSessionLog: vi.fn().mockResolvedValue(true),
  releaseQueueJobSlot: vi.fn().mockResolvedValue(undefined),
  beginBrowserQueueJob: vi.fn().mockResolvedValue(null),
  browserQueueJobFinish: vi.fn(),
  acquireMediaItem: vi.fn(),
  transcribeArtifact: vi.fn(),
  discardArtifact: vi.fn().mockResolvedValue(undefined),
  discardTempWorkDir: vi.fn().mockResolvedValue(undefined),
  saveFailedLinks: vi.fn().mockResolvedValue(0),
  resolveCastboxChannel: vi.fn(),
  uiQueueUnreadRows: vi.fn().mockResolvedValue(0),
}));

import { open } from "@tauri-apps/plugin-dialog";
import { transcribeBrowserTracks } from "../lib/browserWhisper";
import {
  acquireMediaItem,
  beginBrowserQueueJob,
  browserQueueJobFinish,
  cancelQueueJob,
  discardArtifact,
  discardTempWorkDir,
  releaseQueueJobSlot,
  transcribeArtifact,
} from "../lib/invokeSafe";

import { asArtifact } from "../lib/queueLifecycle/testPorts";
import { defaultAppSettings } from "../types/settings";
import type { AcquireOutcome } from "../types/job";
import type { QueueItem } from "../types/queue";
import type { TimedTranscript } from "../types/timedTranscript";

const settingsFixture = {
  ...defaultAppSettings,
  outputDir: "C:\\temp\\v2t-out",
  recursiveFolderScan: false,
  // Several records are started here: a service on this computer, so nothing
  // asks first (card 138).
  apiBaseUrl: "http://127.0.0.1:1/v1",
};

function makeTimedTranscript(text: string): TimedTranscript {
  return {
    text,
    segments: [{ startMs: 0, endMs: 1000, text }],
  };
}

function restoredArtifactItem(id: string): QueueItem {
  return {
    id,
    kind: "url",
    source: `https://example.com/${id}`,
    displayLabel: id,
    language: null,
    acquire: { status: "done", attempts: 1 },
    transcribe: { status: "pending", attempts: 0 },
    artifact: asArtifact({
      workDir: "C:\\work",
      wavPaths: ["C:\\work\\track.wav"],
      sourceMediaFiles: [],
      sourceMediaFilesAreAudio: false,
      date: "2026-01-01",
      displayLabel: id,
      nTracks: 1,
      bytesOnDisk: 2 * 1024 * 1024,
    }),
  };
}

describe("QueuePanel", () => {
  beforeEach(() => {
    vi.clearAllMocks();

    vi.mocked(acquireMediaItem).mockResolvedValue({
      kind: "completed",
      transcriptPath: "/out/transcript.txt",
      summary: "Saved: /out/transcript.txt",
    });

    vi.mocked(transcribeArtifact).mockResolvedValue({
      transcriptPath: "/out/transcript.txt",
      summary: "Saved: /out/transcript.txt",
    } as any);

    vi.mocked(browserQueueJobFinish).mockResolvedValue({
      transcriptPath: "/out/transcript.txt",
      summary: "Saved: /out/transcript.txt",
    });

    vi.mocked(releaseQueueJobSlot).mockResolvedValue(undefined);
    vi.mocked(beginBrowserQueueJob).mockResolvedValue(null);
    vi.mocked(transcribeBrowserTracks).mockResolvedValue([makeTimedTranscript("hello")]);
    vi.mocked(discardArtifact).mockResolvedValue(undefined);
    vi.mocked(loadUiQueue).mockResolvedValue({ status: "loaded", items: [] });
  });

  it("restores persisted queue items on mount", async () => {
    vi.mocked(loadUiQueue).mockResolvedValue({
      status: "loaded",
      items: [
        {
          id: "restored-1",
          kind: "url",
          source: "https://example.com/a",
          displayLabel: "restored-clip",
          language: null,
          acquire: { status: "pending", attempts: 0 },
          transcribe: { status: "pending", attempts: 0 },
        },
      ],
    });

    render(<QueuePanel settings={settingsFixture} readinessComplete={true} />);

    await waitFor(() => {
      expect(screen.getByText("restored-clip")).toBeInTheDocument();
    });
  });

  it("offers images, PDF and DOCX in the file dialog", async () => {
    const user = userEvent.setup();
    render(<QueuePanel settings={settingsFixture} readinessComplete={true} />);
    await user.click(screen.getByRole("button", { name: "Choose files…" }));

    const { filters } = vi.mocked(open).mock.calls[0][0] as { filters: { extensions: string[] }[] };
    // The same files REST takes: recordings and what text extraction reads.
    for (const extension of [
      "mp4", "mp3", "jpg", "jpeg", "png", "gif", "webp", "bmp", "tiff", "tif", "pdf", "docx",
    ]) {
      expect(filters[0].extensions).toContain(extension);
    }
  });

  it("passes the acquired Brief video to transcription", async () => {
    const item = restoredArtifactItem("brief-video");
    item.acquire = { status: "pending", attempts: 0 };
    item.artifact = undefined;
    vi.mocked(loadUiQueue).mockResolvedValue({ status: "loaded", items: [item] });
    vi.mocked(acquireMediaItem).mockResolvedValue({
      kind: "ready",
      ...restoredArtifactItem("brief-video").artifact!,
      videoForBrief: "C:\\work\\brief_video.mp4",
    });

    const user = userEvent.setup();
    render(<QueuePanel settings={settingsFixture} readinessComplete={true} />);
    await screen.findByText("brief-video");
    await user.click(screen.getByTestId("start-queue"));
    await waitFor(() => expect(transcribeArtifact).toHaveBeenCalledWith(
      expect.objectContaining({
        artifact: expect.objectContaining({ videoForBrief: "C:\\work\\brief_video.mp4" }),
      }),
    ));
  });

    it("starts transcription of a restored artifact without downloading it again", async () => {
      const item = restoredArtifactItem("restored");
      vi.mocked(loadUiQueue).mockResolvedValue({ status: "loaded", items: [item] });
      const user = userEvent.setup();
      render(<QueuePanel settings={settingsFixture} readinessComplete={true} />);

      await screen.findByText("restored");
      expect(screen.getByTestId("start-queue")).toBeEnabled();
      await user.click(screen.getByTestId("start-queue"));
      await waitFor(() => expect(transcribeArtifact).toHaveBeenCalledWith(
        expect.objectContaining({ jobId: item.id, artifact: item.artifact }),
      ));
      expect(acquireMediaItem).not.toHaveBeenCalled();
      await waitFor(() => expect(screen.getByTestId("job-status-restored")).toHaveTextContent("done"));
    });

    it("starts a retried transcription without downloading again", async () => {
      const item = restoredArtifactItem("retry");
      item.transcribe = { status: "error", attempts: 1, detail: "Transcription failed" };
      vi.mocked(loadUiQueue).mockResolvedValue({ status: "loaded", items: [item] });
      const user = userEvent.setup();
      render(<QueuePanel settings={settingsFixture} readinessComplete={true} />);

      await screen.findByText("retry");
      expect(screen.getByTestId("start-queue")).toBeDisabled();
      openRecord(); await user.click(screen.getByRole("button", { name: "Retry this video" }));
      expect(screen.getByTestId("start-queue")).toBeEnabled();
      await user.click(screen.getByTestId("start-queue"));
      await waitFor(() => expect(transcribeArtifact).toHaveBeenCalledWith(
        expect.objectContaining({ jobId: item.id, artifact: item.artifact }),
      ));
      expect(acquireMediaItem).not.toHaveBeenCalled();
      await waitFor(() => expect(screen.getByTestId("job-status-retry")).toHaveTextContent("done"));
    });

    it("does not start a completed queue", async () => {
      const item = restoredArtifactItem("completed");
      item.transcribe.status = "done";
      vi.mocked(loadUiQueue).mockResolvedValue({ status: "loaded", items: [item] });
      const user = userEvent.setup();
      render(<QueuePanel settings={settingsFixture} readinessComplete={true} />);

      await screen.findByText("completed");
      expect(screen.getByTestId("start-queue")).toBeDisabled();
      await user.click(screen.getByTestId("start-queue"));
      expect(acquireMediaItem).not.toHaveBeenCalled();
      expect(transcribeArtifact).not.toHaveBeenCalled();
    });

    it.each([
      ["count", { maxPendingArtifacts: 1, maxPendingArtifactsMb: 4096 }],
      ["bytes", { maxPendingArtifacts: 10, maxPendingArtifactsMb: 1 }],
    ])("counts restored artifacts against the backpressure %s limit", async (_limit, limits) => {
      const restored = restoredArtifactItem("restored");
      const pending = restoredArtifactItem("new-download");
      pending.acquire = { status: "pending", attempts: 0 };
      pending.artifact = undefined;
      vi.mocked(loadUiQueue).mockResolvedValue({ status: "loaded", items: [restored, pending] });

      let finishTranscription!: (value: { transcriptPath: string; summary: string }) => void;
      vi.mocked(transcribeArtifact).mockReturnValueOnce(new Promise((resolve) => {
        finishTranscription = resolve;
      }));
      const user = userEvent.setup();
      render(<QueuePanel settings={{ ...settingsFixture, ...limits }} readinessComplete={true} />);

      await screen.findByText("restored");
      await user.click(screen.getByTestId("start-queue"));
      try {
        await waitFor(() => expect(transcribeArtifact).toHaveBeenCalledTimes(1));
        expect(acquireMediaItem).not.toHaveBeenCalled();
      } finally {
        finishTranscription({ transcriptPath: "/out/transcript.txt", summary: "Saved" });
      }
      await waitFor(() => expect(acquireMediaItem).toHaveBeenCalledTimes(1));
    });

  it.each([
    ["browser failure", "browserPrepared", "recognition failed"],
    ["browser cancellation", "browserPrepared", "cancelled"],
    ["browser finish failure", "browserPrepared", "finish failed"],
    ["artifact failure", "ready", "recognition failed"],
  ] as const)("releases backpressure after %s", async (_case, kind, message) => {
    const first = restoredArtifactItem("first");
    const second = restoredArtifactItem("second");
    for (const item of [first, second]) {
      item.acquire = { status: "pending", attempts: 0 };
      item.artifact = undefined;
    }
    vi.mocked(loadUiQueue).mockResolvedValue({ status: "loaded", items: [first, second] });
    const prepared = {
      kind: "browserPrepared" as const,
      tracks: [{ wavPath: "C:\\work\\track.wav", transcriptPath: "C:\\out\\track.txt", skipTranscribe: false }],
      workDir: "C:\\work",
      deleteAudioAfter: true,
      language: "en",
      whisperModelId: "base",
      exportWebVtt: true,
    };
    const ready = { kind: "ready" as const, ...restoredArtifactItem("first").artifact! };
    vi.mocked(acquireMediaItem).mockResolvedValue(kind === "ready" ? ready : prepared);
    if (message === "finish failed") {
      vi.mocked(browserQueueJobFinish).mockRejectedValue(new Error(message));
    } else {
      vi.mocked(transcribeBrowserTracks).mockRejectedValue(new Error(message));
    }
    vi.mocked(transcribeArtifact).mockRejectedValue(new Error(message));
    const user = userEvent.setup();
    render(<QueuePanel settings={{ ...settingsFixture, maxPendingArtifacts: 1 }} readinessComplete={true} />);

    await screen.findByText("first");
    await user.click(screen.getByTestId("start-queue"));
    await expect.poll(() => vi.mocked(acquireMediaItem).mock.calls.length).toBe(2);
    await waitFor(() => expect(screen.queryByTestId("stop-all")).not.toBeInTheDocument());
    expect(screen.getByTestId("job-status-first")).toHaveTextContent(message === "cancelled" ? "stopped" : "error");
    expect(screen.getByTestId("job-status-second")).toHaveTextContent(message === "cancelled" ? "stopped" : "error");
  });

  it.each(["stop-downloads", "stop-all"])("%s cancels a held download before transcription finishes", async (button) => {
    const first = restoredArtifactItem("first");
    const second = restoredArtifactItem("second");
    second.acquire = { status: "pending", attempts: 0 };
    second.artifact = undefined;
    vi.mocked(loadUiQueue).mockResolvedValue({ status: "loaded", items: [first, second] });
    let finish!: (value: { transcriptPath: string; summary: string }) => void;
    vi.mocked(transcribeArtifact).mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
    const user = userEvent.setup();
    render(<QueuePanel settings={{ ...settingsFixture, maxPendingArtifacts: 1 }} readinessComplete={true} />);

    try {
      await screen.findByText("first");
      await user.click(screen.getByTestId("start-queue"));
      await waitFor(() => expect(transcribeArtifact).toHaveBeenCalledTimes(1));
      await user.click(screen.getByTestId(button));
      expect(screen.getByTestId("job-status-second")).toHaveTextContent("stopped");
      expect(acquireMediaItem).not.toHaveBeenCalled();
    } finally {
      await act(async () => finish({ transcriptPath: "/out/transcript.txt", summary: "Saved" }));
    }
    await waitFor(() => expect(screen.queryByTestId("stop-all")).not.toBeInTheDocument());
  });

  it("stop transcription before acquisition finishes: the run ends with the acquisition", async () => {
    const item = restoredArtifactItem("first");
    item.acquire = { status: "pending", attempts: 0 };
    item.artifact = undefined;
    vi.mocked(loadUiQueue).mockResolvedValue({ status: "loaded", items: [item] });
    let finish!: (value: { kind: "completed"; transcriptPath: string; summary: string }) => void;
    vi.mocked(acquireMediaItem).mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
    const user = userEvent.setup();
    render(<QueuePanel settings={settingsFixture} readinessComplete={true} />);

    try {
      await screen.findByText("first");
      await user.click(screen.getByTestId("start-queue"));
      await waitFor(() => expect(acquireMediaItem).toHaveBeenCalledTimes(1));
      await user.click(screen.getByTestId("stop-transcription"));
      expect(screen.getByTestId("stop-all")).toBeInTheDocument();
    } finally {
      await act(async () => finish({ kind: "completed", transcriptPath: "/out/transcript.txt", summary: "Saved" }));
    }
    await waitFor(() => expect(screen.queryByTestId("stop-all")).not.toBeInTheDocument());
  });

  it("finishes a blocked queue after transcription is stopped and resumes later", async () => {
    const first = restoredArtifactItem("first");
    const second = restoredArtifactItem("second");
    const third = restoredArtifactItem("third");
    for (const item of [second, third]) {
      item.acquire = { status: "pending", attempts: 0 };
      item.artifact = undefined;
    }
    vi.mocked(loadUiQueue).mockResolvedValue({ status: "loaded", items: [first, second, third] });
    let cancel!: (error: Error) => void;
    vi.mocked(transcribeArtifact).mockReturnValueOnce(new Promise((_, reject) => { cancel = reject; }));
    vi.mocked(acquireMediaItem).mockResolvedValue({
      kind: "browserPrepared",
      tracks: [{ wavPath: "C:\\work\\track.wav", transcriptPath: "C:\\out\\track.txt", skipTranscribe: false }],
      workDir: "C:\\work",
      deleteAudioAfter: true,
      language: "en",
      whisperModelId: "base",
      exportWebVtt: true,
    });
    const user = userEvent.setup();
    render(<QueuePanel settings={{ ...settingsFixture, maxPendingArtifacts: 1 }} readinessComplete={true} />);

    await screen.findByText("first");
    await user.click(screen.getByTestId("start-queue"));
    await waitFor(() => expect(transcribeArtifact).toHaveBeenCalledTimes(1));
    await user.click(screen.getByTestId("stop-transcription"));
    await act(async () => cancel(new Error("cancelled")));
    await waitFor(() => expect(screen.queryByTestId("stop-all")).not.toBeInTheDocument());
    expect(acquireMediaItem).not.toHaveBeenCalled();
    expect(screen.getByTestId("start-queue")).toBeEnabled();

    await user.click(screen.getByTestId("start-queue"));
    await waitFor(() => expect(acquireMediaItem).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(screen.queryByTestId("stop-all")).not.toBeInTheDocument());
    expect(screen.getByTestId("job-status-second")).toHaveTextContent("done");
    expect(screen.getByTestId("job-status-third")).toHaveTextContent("done");
  });

  it("hides stop buttons while idle", () => {
    render(<QueuePanel settings={settingsFixture} readinessComplete={true} />);
    expect(screen.queryByTestId("stop-all")).not.toBeInTheDocument();
    expect(screen.queryByTestId("stop-downloads")).not.toBeInTheDocument();
    expect(screen.queryByTestId("stop-transcription")).not.toBeInTheDocument();
  });

  it("shows source, shared batch profile, and queue when ready", () => {
    render(<QueuePanel settings={settingsFixture} readinessComplete={true} />);
    expect(screen.getByRole("heading", { name: "Get text from video and audio" })).toBeVisible();
    expect(screen.getByTestId("batch-profile-bar")).toHaveTextContent("Defaults");
    expect(screen.getByRole("complementary", { name: "Records" })).toBeVisible();
  });

  it("toggles VTT / Video / Audio chips and persists settings", async () => {
    const user = userEvent.setup();
    const onPersistSettings = vi.fn().mockResolvedValue(undefined);

    render(
      <QueuePanel
        settings={{
          ...settingsFixture,
          exportWebVtt: false,
          keepDownloadedVideo: false,
          keepDownloadedAudio: false,
          keepMediaInfo: false,
        }}
        readinessComplete={true}
        onPersistSettings={onPersistSettings}
      />,
    );

    // Owner decision № 26: the TXT plaque is gone (the text is always saved; Settings says so).
    expect(screen.queryByTestId("output-chip-txt")).toBeNull();
    expect(screen.getByTestId("output-chip-vtt")).toHaveAttribute("aria-pressed", "false");

    await user.click(screen.getByTestId("output-chip-vtt"));
    expect(onPersistSettings).toHaveBeenCalledWith(
      expect.objectContaining({ exportWebVtt: true }),
    );

    await user.click(screen.getByTestId("output-chip-video"));
    expect(onPersistSettings).toHaveBeenCalledWith(
      expect.objectContaining({ keepDownloadedVideo: true }),
    );

    await user.click(screen.getByTestId("output-chip-audio"));
    expect(onPersistSettings).toHaveBeenCalledWith(
      expect.objectContaining({ keepDownloadedAudio: true }),
    );

    await user.click(screen.getByTestId("output-chip-info"));
    expect(onPersistSettings).toHaveBeenCalledWith(
      expect.objectContaining({ keepMediaInfo: true }),
    );
  });

  it("offers no start while setup is incomplete, but says why", () => {
    render(<QueuePanel settings={settingsFixture} readinessComplete={false} />);
    expect(screen.queryByTestId("start-queue")).toBeNull();
    expect(screen.getByTestId("not-ready")).toBeInTheDocument();
  });

  it("uses the default language and allows a per-item override", async () => {
    const user = userEvent.setup();

    render(<QueuePanel settings={{ ...settingsFixture, language: "de" }} readinessComplete={true} />);

    expect(screen.getByTestId("batch-language-select")).toHaveValue("de");

    await user.type(screen.getByTestId("url-input"), "https://example.com/video");
    await user.click(screen.getByTestId("add-urls"));

    openRecord();
    const itemLanguage = document.querySelector(".queue-language-select") as HTMLSelectElement;
    expect(itemLanguage).toHaveValue("de");

    await user.selectOptions(itemLanguage, "uk");
    await user.click(screen.getByTestId("start-queue"));

    await waitFor(() => {
      expect(acquireMediaItem).toHaveBeenCalled();
      const call = vi.mocked(acquireMediaItem).mock.calls[0]?.[0];
      expect(call).toBeTruthy();
      expect(call?.settings).toEqual(expect.objectContaining({ language: "uk" }));
    });
  });

  it("adds URLs and completes acquire/transcribe stages", async () => {
    const user = userEvent.setup();
    render(<QueuePanel settings={settingsFixture} readinessComplete={true} />);

    await user.type(screen.getByTestId("url-input"), "https://example.com/video");
    await user.click(screen.getByTestId("add-urls"));

    expect(screen.getAllByTestId("queue-row")).toHaveLength(1);
    await user.click(screen.getByTestId("start-queue"));

    await waitFor(() => {
      const el = document.querySelector('[data-testid^="job-status-"]');
      expect(el?.textContent).toBe("done");
    });

    await waitFor(() => {
      expect(screen.getByTestId("queue-panel")).toHaveAttribute(
        "data-queue-running",
        "false",
      );
    });
  });

  it("stop downloads cancels only acquire stage (transcription continues)", async () => {
    const user = userEvent.setup();

    let resolveSecondAcquire!: (v: any) => void;
    const secondAcquireDeferred = new Promise<any>((r) => {
      resolveSecondAcquire = r;
    });

    // Control the first item's WASM completion.
    let resolveWasm!: (v: TimedTranscript[]) => void;
    const wasmControl = new Promise<TimedTranscript[]>((resolve) => {
      resolveWasm = resolve;
    });

    const firstBrowserPrepared = {
      kind: "browserPrepared",
      tracks: [
        {
          wavPath: "C:\\work\\track.wav",
          transcriptPath: "C:\\temp\\v2t-out\\track.txt",
          skipTranscribe: false,
        },
      ],
      workDir: "C:\\work",
      deleteAudioAfter: true,
      language: "en",
      whisperModelId: "base",
      exportWebVtt: true,
    };

    vi.mocked(acquireMediaItem)
      .mockResolvedValueOnce(firstBrowserPrepared as any)
      .mockImplementationOnce(() => secondAcquireDeferred);

    vi.mocked(transcribeBrowserTracks).mockReturnValueOnce(wasmControl as any);

    render(<QueuePanel settings={settingsFixture} readinessComplete={true} />);

    await user.type(screen.getByTestId("url-input"), "https://example.com/a\nhttps://example.com/b");
    await user.click(screen.getByTestId("add-urls"));
    expect(screen.getAllByTestId("queue-row")).toHaveLength(2);
    await user.click(screen.getByTestId("start-queue"));

    await waitFor(() => expect(transcribeBrowserTracks).toHaveBeenCalledTimes(1));
    await user.click(screen.getByTestId("stop-downloads"));

    const acquireCancels = vi.mocked(cancelQueueJob).mock.calls
      .map((c: any[]) => c[0])
      .filter((v: unknown) => typeof v === "string" && v.endsWith(":acquire"));
    expect(acquireCancels.length).toBeGreaterThanOrEqual(1);

    const transcribeCancels = vi.mocked(cancelQueueJob).mock.calls
      .map((c: any[]) => c[0])
      .filter((v: unknown) => typeof v === "string" && v.endsWith(":transcribe"));
    expect(transcribeCancels.length).toBe(0);

    // Let the second acquire finish after cancellation: its audio is kept and
    // goes on to transcription (card 60).
    vi.mocked(transcribeBrowserTracks).mockResolvedValueOnce([makeTimedTranscript("late")]);
    resolveSecondAcquire(firstBrowserPrepared);
    // Let the first transcription finish.
    resolveWasm([makeTimedTranscript("hello")]);

    await waitFor(() => {
      expect(browserQueueJobFinish).toHaveBeenCalledTimes(2);
    });

    await waitFor(() => {
      const statusEls = document.querySelectorAll('[data-testid^="job-status-"]');
      const texts = [...statusEls].map((el) => el.textContent);
      expect(texts).toEqual(["done", "done"]);
    });
    // The finish command frees the slot itself.
    expect(releaseQueueJobSlot).not.toHaveBeenCalled();
  });

  it.each(["stop-transcription", "stop-all"])("%s releases a prepared job waiting for transcription", async (button) => {
    const first = restoredArtifactItem("first");
    const second = restoredArtifactItem("second");
    for (const item of [first, second]) {
      item.artifact = undefined;
      item.browserPrepared = {
        tracks: [{ wavPath: "C:\\work\\track.wav", transcriptPath: "C:\\out\\track.txt", skipTranscribe: false }],
        workDir: "C:\\work",
        deleteAudioAfter: true,
        language: null,
        whisperModelId: "base",
        exportWebVtt: false,
      };
    }
    vi.mocked(loadUiQueue).mockResolvedValue({ status: "loaded", items: [first, second] });
    let resolveWasm!: (value: TimedTranscript[]) => void;
    vi.mocked(transcribeBrowserTracks).mockReturnValueOnce(new Promise((resolve) => { resolveWasm = resolve; }));
    const user = userEvent.setup();
    render(<QueuePanel settings={{ ...settingsFixture, transcribeConcurrency: 1 }} readinessComplete={true} />);

    await screen.findByText("first");
    await user.click(screen.getByTestId("start-queue"));
    await waitFor(() => expect(transcribeBrowserTracks).toHaveBeenCalledTimes(1));
    await user.click(screen.getByTestId(button));
    expect(releaseQueueJobSlot).toHaveBeenCalledWith("second");
    await act(async () => resolveWasm([makeTimedTranscript("hello")]));
    await waitFor(() => expect(screen.queryByTestId("stop-all")).not.toBeInTheDocument());
    expect(releaseQueueJobSlot).toHaveBeenCalledWith("first");
    expect(releaseQueueJobSlot).toHaveBeenCalledTimes(2);
  });

  // Card 60: the row's language wins over the one stored when the audio was prepared.
  it("transcribes prepared browser audio in the row's current language", async () => {
    const item = restoredArtifactItem("browser-language");
    item.language = "uk";
    item.artifact = undefined;
    item.browserPrepared = {
      tracks: [{ wavPath: "C:\\work\\track.wav", transcriptPath: "C:\\out\\track.txt", skipTranscribe: false }],
      workDir: "C:\\work",
      deleteAudioAfter: true,
      language: "en",
      whisperModelId: "base",
      exportWebVtt: false,
    };
    vi.mocked(loadUiQueue).mockResolvedValue({ status: "loaded", items: [item] });
    vi.mocked(transcribeBrowserTracks).mockResolvedValue([makeTimedTranscript("hello")]);
    const user = userEvent.setup();
    render(<QueuePanel settings={settingsFixture} readinessComplete={true} />);

    await screen.findByText("browser-language");
    await user.click(screen.getByTestId("start-queue"));
    await waitFor(() => expect(transcribeBrowserTracks).toHaveBeenCalledTimes(1));
    expect(vi.mocked(transcribeBrowserTracks).mock.calls[0][0].language).toBe("uk");
  });

  it("releases the browser slot when stopped during its initialization", async () => {
    const item = restoredArtifactItem("restored-browser");
    item.artifact = undefined;
    item.browserPrepared = {
      tracks: [{ wavPath: "C:\\work\\track.wav", transcriptPath: "C:\\out\\track.txt", skipTranscribe: false }],
      workDir: "C:\\work",
      deleteAudioAfter: true,
      language: null,
      whisperModelId: "base",
      exportWebVtt: false,
    };
    vi.mocked(loadUiQueue).mockResolvedValue({ status: "loaded", items: [item] });
    let finishStart!: () => void;
    vi.mocked(beginBrowserQueueJob).mockReturnValueOnce(new Promise((resolve) => { finishStart = () => resolve(null); }));
    const user = userEvent.setup();
    render(<QueuePanel settings={settingsFixture} readinessComplete={true} />);

    await screen.findByText("restored-browser");
    await user.click(screen.getByTestId("start-queue"));
    await waitFor(() => expect(beginBrowserQueueJob).toHaveBeenCalledWith(expect.objectContaining({ jobId: item.id })));
    await user.click(screen.getByTestId("stop-transcription"));
    await act(async () => finishStart());
    await waitFor(() => expect(screen.queryByTestId("stop-all")).not.toBeInTheDocument());
    expect(transcribeBrowserTracks).not.toHaveBeenCalled();
    expect(releaseQueueJobSlot).toHaveBeenCalledWith(item.id);
  });

  it.each(["acquire", "transcribe"] as const)("stop-all releases both browser slots during parallel %s", async (stage) => {
    const prepared = {
      kind: "browserPrepared",
      tracks: [{ wavPath: "C:\\work\\track.wav", transcriptPath: "C:\\out\\track.txt", skipTranscribe: false }],
      workDir: "C:\\work",
      deleteAudioAfter: true,
      language: null,
      whisperModelId: "base",
      exportWebVtt: false,
    } satisfies AcquireOutcome;
    const items = ["first", "second"].map((id) => {
      const item = restoredArtifactItem(id);
      item.artifact = undefined;
      if (stage === "acquire") {
        item.acquire = { status: "pending", attempts: 0 };
      } else {
        item.browserPrepared = prepared;
      }
      return item;
    });
    vi.mocked(loadUiQueue).mockResolvedValue({ status: "loaded", items });
    const finishes = items.map(() => {
      if (stage === "acquire") {
        let finish!: (value: AcquireOutcome) => void;
        vi.mocked(acquireMediaItem).mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
        return () => finish(prepared);
      }
      let finish!: (value: TimedTranscript[]) => void;
      vi.mocked(transcribeBrowserTracks).mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
      return () => finish([makeTimedTranscript("hello")]);
    });
    const user = userEvent.setup();
    render(<QueuePanel settings={{ ...settingsFixture, acquireConcurrency: 2, transcribeConcurrency: 2, maxPendingArtifacts: 2 }} readinessComplete={true} />);

    await screen.findByText("first");
    await user.click(screen.getByTestId("start-queue"));
    await waitFor(() => expect(stage === "acquire" ? acquireMediaItem : transcribeBrowserTracks).toHaveBeenCalledTimes(2));
    await user.click(screen.getByTestId("stop-all"));
    try {
      await act(async () => finishes[0]());
      expect(releaseQueueJobSlot).toHaveBeenCalledWith("first");
      expect(screen.getByTestId("queue-panel")).toHaveAttribute("data-queue-running", "true");
    } finally {
      await act(async () => finishes[1]());
    }

    await waitFor(() => expect(screen.queryByTestId("stop-all")).not.toBeInTheDocument());
    expect(releaseQueueJobSlot).toHaveBeenCalledWith("second");
    expect(browserQueueJobFinish).not.toHaveBeenCalled();
    for (const { id } of items) {
      expect(screen.getByTestId(`job-status-${id}`)).toHaveTextContent("stopped");
    }
  });

  it("allows a stopped download to be retried and completed", async () => {
    let stopAcquire!: (reason: Error) => void;
    vi.mocked(acquireMediaItem).mockImplementationOnce(() => new Promise((_resolve, reject) => {
      stopAcquire = reject;
    }));
    const user = userEvent.setup();
    render(<QueuePanel settings={settingsFixture} readinessComplete={true} />);
    await user.type(screen.getByTestId("url-input"), "https://example.com/stopped");
    await user.click(screen.getByTestId("add-urls"));
    await user.click(screen.getByTestId("start-queue"));
    await waitFor(() => expect(acquireMediaItem).toHaveBeenCalledTimes(1));
    await user.click(screen.getByTestId("stop-all"));
    await act(async () => stopAcquire(new Error("Job cancelled")));
    await waitFor(() => expect(screen.getByTestId("queue-panel")).toHaveAttribute("data-queue-running", "false"));
    expect(screen.getByTestId(/^job-status-/)).toHaveTextContent("stopped");
    openRecord(); await user.click(screen.getByRole("button", { name: "Retry this video" }));
    await user.click(screen.getByTestId("start-queue"));
    await waitFor(() => expect(screen.getByTestId(/^job-status-/)).toHaveTextContent("done"));
    expect(acquireMediaItem).toHaveBeenCalledTimes(2);
  });

  it("retries a cancelled transcription with the files it kept", async () => {
    const item = restoredArtifactItem("stopped-transcription");
    let cancel!: (reason: Error) => void;
    vi.mocked(transcribeArtifact).mockImplementationOnce(() => new Promise((_resolve, reject) => {
      cancel = reject;
    }));
    vi.mocked(loadUiQueue).mockResolvedValue({ status: "loaded", items: [item] });
    const user = userEvent.setup();
    render(<QueuePanel settings={settingsFixture} readinessComplete={true} />);
    await screen.findByText("stopped-transcription");
    await user.click(screen.getByTestId("start-queue"));
    await waitFor(() => expect(transcribeArtifact).toHaveBeenCalledTimes(1));
    await user.click(screen.getByTestId("stop-transcription"));
    await act(async () => cancel(new Error("cancelled")));
    await waitFor(() => expect(screen.getByTestId("queue-panel")).toHaveAttribute("data-queue-running", "false"));
    expect(discardArtifact).not.toHaveBeenCalled();
    openRecord(); await user.click(screen.getByRole("button", { name: "Retry this video" }));
    await user.click(screen.getByTestId("start-queue"));
    await waitFor(() => expect(screen.getByTestId("job-status-stopped-transcription")).toHaveTextContent("done"));
    expect(acquireMediaItem).not.toHaveBeenCalled();
    expect(transcribeArtifact).toHaveBeenCalledTimes(2);
  });

  it("does not cancel unavailable URL work when stopping a local batch", async () => {
    const remote = restoredArtifactItem("remote");
    remote.acquire.status = "pending";
    remote.artifact = undefined;
    const local = restoredArtifactItem("local");
    local.kind = "file";
    local.source = "C:\\media\\a.mp4";
    local.acquire.status = "pending";
    local.artifact = undefined;
    let stopAcquire!: (reason: Error) => void;
    vi.mocked(acquireMediaItem).mockImplementationOnce(() => new Promise((_resolve, reject) => { stopAcquire = reject; }));
    vi.mocked(loadUiQueue).mockResolvedValue({ status: "loaded", items: [remote, local] });
    const user = userEvent.setup();
    render(<QueuePanel settings={settingsFixture} readinessComplete={true} ytDlpAvailable={false} />);
    await screen.findByText("local");
    await user.click(screen.getByTestId("start-queue"));
    await waitFor(() => expect(acquireMediaItem).toHaveBeenCalledTimes(1));
    await user.click(screen.getByTestId("stop-all"));
    await act(async () => stopAcquire(new Error("Job cancelled")));
    await waitFor(() => expect(screen.getByTestId("queue-panel")).toHaveAttribute("data-queue-running", "false"));
    expect(screen.getByTestId("job-status-remote")).toHaveTextContent("pending");
    expect(screen.getByTestId("job-status-local")).toHaveTextContent("stopped");
  });

  it("stop transcription cancels only transcribe stage (skips browser finish)", async () => {
    const user = userEvent.setup();

    const browserPrepared = {
      kind: "browserPrepared",
      tracks: [
        {
          wavPath: "C:\\work\\track.wav",
          transcriptPath: "C:\\temp\\v2t-out\\track.txt",
          skipTranscribe: false,
        },
      ],
      workDir: "C:\\work",
      deleteAudioAfter: true,
      language: "en",
      whisperModelId: "base",
      exportWebVtt: true,
    };

    let resolveWasm!: (v: TimedTranscript[]) => void;
    const wasmDeferred = new Promise<TimedTranscript[]>((resolve) => {
      resolveWasm = resolve;
    });

    vi.mocked(acquireMediaItem).mockResolvedValue(browserPrepared as any);
    vi.mocked(transcribeBrowserTracks).mockReturnValueOnce(wasmDeferred as any);

    render(<QueuePanel settings={settingsFixture} readinessComplete={true} />);

    await user.type(screen.getByTestId("url-input"), "https://example.com/browser");
    await user.click(screen.getByTestId("add-urls"));
    await user.click(screen.getByTestId("start-queue"));

    await waitFor(() => expect(transcribeBrowserTracks).toHaveBeenCalledTimes(1));
    await user.click(screen.getByTestId("stop-transcription"));

    const transcribeCancels = vi.mocked(cancelQueueJob).mock.calls
      .map((c: any[]) => c[0])
      .filter((v: unknown) => typeof v === "string" && v.endsWith(":transcribe"));
    expect(transcribeCancels.length).toBeGreaterThanOrEqual(1);

    const acquireCancels = vi.mocked(cancelQueueJob).mock.calls
      .map((c: any[]) => c[0])
      .filter((v: unknown) => typeof v === "string" && v.endsWith(":acquire"));
    expect(acquireCancels.length).toBe(0);

    resolveWasm([makeTimedTranscript("hello")]);

    await waitFor(() => {
      const el = document.querySelector('[data-testid^="job-status-"]');
      expect(el?.textContent).toBe("stopped");
    });

    expect(browserQueueJobFinish).not.toHaveBeenCalled();
    expect(releaseQueueJobSlot).toHaveBeenCalledTimes(1);

    // Card 60: Retry recognises the same audio again, without a new download.
    vi.mocked(transcribeBrowserTracks).mockResolvedValueOnce([makeTimedTranscript("again")]);
    await waitFor(() => expect(screen.getByTestId("queue-panel")).toHaveAttribute("data-queue-running", "false"));
    openRecord(); await user.click(screen.getByRole("button", { name: "Retry this video" }));
    await waitFor(() => expect(screen.getByTestId("start-queue")).toBeEnabled());
    await user.click(screen.getByTestId("start-queue"));
    await waitFor(() => expect(screen.getByTestId(/^job-status-/)).toHaveTextContent("done"));
    expect(acquireMediaItem).toHaveBeenCalledTimes(1);
    expect(transcribeBrowserTracks).toHaveBeenCalledTimes(2);
    expect(discardTempWorkDir).not.toHaveBeenCalled();
  });

  it("applies backpressure: second acquire waits for pending transcription", async () => {
    const user = userEvent.setup();

    const settings = {
      ...settingsFixture,
      maxPendingArtifacts: 1,
      maxPendingArtifactsMb: 4096,
    };

    let resolveWasm!: (v: TimedTranscript[]) => void;
    const wasmDeferred = new Promise<TimedTranscript[]>((resolve) => {
      resolveWasm = resolve;
    });

    const firstBrowserPrepared = {
      kind: "browserPrepared",
      tracks: [
        {
          wavPath: "C:\\work\\track.wav",
          transcriptPath: "C:\\temp\\v2t-out\\track.txt",
          skipTranscribe: false,
        },
      ],
      workDir: "C:\\work",
      deleteAudioAfter: true,
      language: "en",
      whisperModelId: "base",
      exportWebVtt: true,
    };

    let acquireCallCount = 0;
    vi.mocked(acquireMediaItem).mockImplementation(() => {
      acquireCallCount += 1;
      if (acquireCallCount === 1) return Promise.resolve(firstBrowserPrepared as any);
      return Promise.resolve(firstBrowserPrepared as any);
    });

    vi.mocked(transcribeBrowserTracks).mockReturnValueOnce(wasmDeferred as any);

    render(<QueuePanel settings={settings} readinessComplete={true} />);

    await user.type(
      screen.getByTestId("url-input"),
      "https://example.com/one\nhttps://example.com/two",
    );
    await user.click(screen.getByTestId("add-urls"));
    await user.click(screen.getByTestId("start-queue"));

    await waitFor(() => expect(transcribeBrowserTracks).toHaveBeenCalledTimes(1));
    expect(acquireCallCount).toBe(1);

    // Let the first transcription finish, freeing backpressure.
    resolveWasm([makeTimedTranscript("hello")]);

    await waitFor(() => {
      expect(browserQueueJobFinish).toHaveBeenCalled();
    });

    await waitFor(() => {
      expect(acquireCallCount).toBe(2);
    });
  });

  it("finishes browserPrepared with prepared exportWebVtt = true even if current settings differ", async () => {
    const user = userEvent.setup();
    const replanned = [{
      wavPath: "C:\\work\\track.wav",
      transcriptPath: "C:\\temp\\v2t-out\\track (2).txt",
      skipTranscribe: false,
    }];
    vi.mocked(beginBrowserQueueJob).mockResolvedValueOnce(replanned);

    vi.mocked(acquireMediaItem).mockResolvedValue({
      kind: "browserPrepared",
      tracks: [
        {
          wavPath: "C:\\work\\track.wav",
          transcriptPath: "C:\\temp\\v2t-out\\track.txt",
          skipTranscribe: false,
        },
      ],
      workDir: "C:\\work",
      deleteAudioAfter: true,
      language: "en",
      whisperModelId: "base",
      exportWebVtt: true,
    } as any);

    vi.mocked(transcribeBrowserTracks).mockResolvedValue([
      makeTimedTranscript("hello"),
    ]);

    render(
      <QueuePanel
        settings={{ ...settingsFixture, exportWebVtt: false }}
        readinessComplete={true}
      />,
    );

    await user.type(screen.getByTestId("url-input"), "https://example.com/browser");
    await user.click(screen.getByTestId("add-urls"));
    await user.click(screen.getByTestId("start-queue"));

    await waitFor(() => expect(browserQueueJobFinish).toHaveBeenCalledTimes(1));
    expect(beginBrowserQueueJob).toHaveBeenCalledWith(
      expect.objectContaining({ settings: expect.objectContaining({ exportWebVtt: true }) }),
    );
    expect(transcribeBrowserTracks).toHaveBeenCalledWith(
      expect.objectContaining({ exportWebVtt: true, tracks: replanned }),
    );
    expect(browserQueueJobFinish).toHaveBeenCalledWith(
      expect.objectContaining({
        exportWebVtt: true,
        tracks: replanned,
      }),
    );
  });

  it("keeps browserPrepared exportWebVtt=false and passes it through", async () => {
    const user = userEvent.setup();

    vi.mocked(acquireMediaItem).mockResolvedValue({
      kind: "browserPrepared",
      tracks: [
        {
          wavPath: "C:\\work\\track.wav",
          transcriptPath: "C:\\temp\\v2t-out\\track.txt",
          skipTranscribe: false,
        },
      ],
      workDir: "C:\\work",
      deleteAudioAfter: false,
      language: null,
      whisperModelId: "base",
      exportWebVtt: false,
    } as any);

    vi.mocked(transcribeBrowserTracks).mockResolvedValue([makeTimedTranscript("legacy")]);

    render(
      <QueuePanel
        settings={{ ...settingsFixture, exportWebVtt: false }}
        readinessComplete={true}
      />,
    );

    await user.type(
      screen.getByTestId("url-input"),
      "https://example.com/legacy-browser",
    );
    await user.click(screen.getByTestId("add-urls"));
    await user.click(screen.getByTestId("start-queue"));

    await waitFor(() => expect(browserQueueJobFinish).toHaveBeenCalledTimes(1));
    expect(transcribeBrowserTracks).toHaveBeenCalledWith(
      expect.objectContaining({ exportWebVtt: false }),
    );
    expect(browserQueueJobFinish).toHaveBeenCalledWith(
      expect.objectContaining({
        exportWebVtt: false,
      }),
    );
  });

  it("stop transcription after WASM resolve skips finish, releases slot once, UI cancelled", async () => {
    const user = userEvent.setup();

    let resolveWasm!: (value: TimedTranscript[]) => void;
    const wasmDeferred = new Promise<TimedTranscript[]>((resolve) => {
      resolveWasm = resolve;
    });

    vi.mocked(acquireMediaItem).mockResolvedValue({
      kind: "browserPrepared",
      tracks: [
        {
          wavPath: "C:\\work\\track.wav",
          transcriptPath: "C:\\temp\\v2t-out\\track.txt",
          skipTranscribe: false,
        },
      ],
      workDir: "C:\\work",
      deleteAudioAfter: true,
      language: "en",
      whisperModelId: "base",
      exportWebVtt: true,
    } as any);

    vi.mocked(transcribeBrowserTracks).mockReturnValueOnce(wasmDeferred as any);

    render(<QueuePanel settings={settingsFixture} readinessComplete={true} />);

    await user.type(screen.getByTestId("url-input"), "https://example.com/stop-before-finish");
    await user.click(screen.getByTestId("add-urls"));
    await user.click(screen.getByTestId("start-queue"));

    await waitFor(() => expect(transcribeBrowserTracks).toHaveBeenCalledTimes(1));
    await user.click(screen.getByTestId("stop-transcription"));
    expect(cancelQueueJob).toHaveBeenCalled();

    resolveWasm([makeTimedTranscript("hello")]);

    await waitFor(() => {
      const el = document.querySelector('[data-testid^="job-status-"]');
      expect(el?.textContent).toBe("stopped");
    });

    expect(browserQueueJobFinish).not.toHaveBeenCalled();
    expect(releaseQueueJobSlot).toHaveBeenCalledTimes(1);

    await waitFor(() => {
      expect(screen.getByTestId("queue-panel")).toHaveAttribute(
        "data-queue-running",
        "false",
      );
    });
  });

  it("stop transcription during browser finish gate releases slot once, UI cancelled", async () => {
    const user = userEvent.setup();
    let resolveFinishImport!: () => void;
    const finishImportGate = new Promise<void>((resolve) => {
      resolveFinishImport = resolve;
    });

    let finishInvokeCount = 0;

    vi.mocked(acquireMediaItem).mockResolvedValue({
      kind: "browserPrepared",
      tracks: [
        {
          wavPath: "C:\\work\\track.wav",
          transcriptPath: "C:\\temp\\v2t-out\\track.txt",
          skipTranscribe: false,
        },
      ],
      workDir: "C:\\work",
      deleteAudioAfter: true,
      language: "en",
      whisperModelId: "base",
      exportWebVtt: true,
    } as any);

    vi.mocked(transcribeBrowserTracks).mockResolvedValue([makeTimedTranscript("hello")]);

    vi.mocked(browserQueueJobFinish).mockImplementation(async (args: any) => {
      await finishImportGate;
      if (args.shouldStop()) {
        throw new Error("Job cancelled");
      }
      finishInvokeCount += 1;
      return {
        transcriptPath: "C:\\temp\\v2t-out\\track.txt",
        summary: "Saved: C:\\temp\\v2t-out\\track.txt",
      };
    });

    render(<QueuePanel settings={settingsFixture} readinessComplete={true} />);

    await user.type(
      screen.getByTestId("url-input"),
      "https://example.com/stop-finish-toctou",
    );
    await user.click(screen.getByTestId("add-urls"));
    await user.click(screen.getByTestId("start-queue"));

    await waitFor(() => expect(browserQueueJobFinish).toHaveBeenCalledTimes(1));
    await user.click(screen.getByTestId("stop-transcription"));
    expect(cancelQueueJob).toHaveBeenCalled();

    resolveFinishImport();

    await waitFor(() => {
      const el = document.querySelector('[data-testid^="job-status-"]');
      expect(el?.textContent).toBe("stopped");
    });

    expect(finishInvokeCount).toBe(0);
    expect(releaseQueueJobSlot).toHaveBeenCalledTimes(1);

    await waitFor(() => {
      expect(screen.getByTestId("queue-panel")).toHaveAttribute(
        "data-queue-running",
        "false",
      );
    });
  });
});

describe("Brief chip", () => {
  it("Brief chip is disabled when geminiApiKey is empty", async () => {
    const settings = { ...settingsFixture, geminiApiKey: "", generateBrief: false };
    render(
      <QueuePanel
        settings={settings}
        readinessComplete={true}
        onPersistSettings={vi.fn()}
        onOpenOutputSettings={undefined}
      />,
    );
    const briefChip = screen.getByTestId("output-chip-brief");
    expect(briefChip).toBeDisabled();
  });

  it("FDD chip label is used when briefDocMode is fdd", async () => {
    const settings = {
      ...settingsFixture,
      geminiApiKey: "test-key",
      generateBrief: false,
      briefDocMode: "fdd" as const,
    };
    render(
      <QueuePanel
        settings={settings}
        readinessComplete={true}
        onPersistSettings={vi.fn()}
        onOpenOutputSettings={undefined}
      />,
    );
    expect(screen.getByTestId("output-chip-brief")).toHaveTextContent("FDD");
  });

  it("Brief chip is enabled when geminiApiKey is set", async () => {
    const settings = {
      ...settingsFixture,
      geminiApiKey: "test-key",
      generateBrief: false,
      briefDocMode: "brief" as const,
    };
    render(
      <QueuePanel
        settings={settings}
        readinessComplete={true}
        onPersistSettings={vi.fn()}
        onOpenOutputSettings={undefined}
      />,
    );
    const briefChip = screen.getByTestId("output-chip-brief");
    expect(briefChip).not.toBeDisabled();
    expect(briefChip).toHaveTextContent("Summary");
  });

  it("clicking Brief chip when privacy not acknowledged shows privacy warning", async () => {
    const user = userEvent.setup();
    const onPersist = vi.fn();
    const settings = {
      ...settingsFixture,
      geminiApiKey: "test-key",
      generateBrief: false,
      briefProviderPrivacyAcknowledged: false,
    };
    render(
      <QueuePanel
        settings={settings}
        readinessComplete={true}
        onPersistSettings={onPersist}
        onOpenOutputSettings={undefined}
      />,
    );
    await user.click(screen.getByTestId("output-chip-brief"));
    // Privacy warning should appear, but onPersist should NOT have been called yet
    expect(screen.getByRole("alert")).toBeInTheDocument();
    expect(onPersist).not.toHaveBeenCalled();
  });

  it("confirming privacy warning enables Brief and VTT", async () => {
    const user = userEvent.setup();
    const onPersist = vi.fn();
    const settings = {
      ...settingsFixture,
      geminiApiKey: "test-key",
      generateBrief: false,
      exportWebVtt: false,
      briefProviderPrivacyAcknowledged: false,
    };
    render(
      <QueuePanel
        settings={settings}
        readinessComplete={true}
        onPersistSettings={onPersist}
        onOpenOutputSettings={undefined}
      />,
    );
    await user.click(screen.getByTestId("output-chip-brief"));
    // Click confirm button
    const confirmBtn = screen.getByRole("button", { name: /i understand/i });
    await user.click(confirmBtn);
    expect(onPersist).toHaveBeenCalledWith(
      expect.objectContaining({
        generateBrief: true,
        exportWebVtt: true,
        briefProviderPrivacyAcknowledged: true,
      }),
    );
  });
});

