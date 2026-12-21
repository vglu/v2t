/** Card 97: the buttons of the processing screen, through the real queue. */
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { QueuePanel } from "./QueuePanel";
import { openRecord } from "../test/records";

const { loadUiQueue, handlers, invoke } = vi.hoisted(() => ({
  loadUiQueue: vi.fn(),
  handlers: new Map<string, (event: { payload: unknown }) => void>(),
  invoke: vi.fn(),
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ onDragDropEvent: async () => () => {} }),
}));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn().mockResolvedValue(null) }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (name: string, handler: (event: { payload: unknown }) => void) => {
    handlers.set(name, handler);
    return () => handlers.delete(name);
  }),
}));
vi.mock("../lib/browserWhisper", () => ({ transcribeBrowserTracks: vi.fn() }));
vi.mock("../lib/invokeSafe", () => ({
  loadUiQueueState: vi.fn(async () => {
    const { storedState } = await import("../lib/queueLifecycle/testPorts");
    return { status: "loaded", ...storedState<{ id: string }>(await loadUiQueue()) };
  }),
  cancelQueueJob: vi.fn().mockResolvedValue(undefined),
  sessionLogAppendUi: vi.fn().mockResolvedValue(undefined),
  acquireMediaItem: vi.fn(),
  transcribeArtifact: vi.fn(),
  discardArtifact: vi.fn().mockResolvedValue(undefined),
  discardTempWorkDir: vi.fn().mockResolvedValue(undefined),
  releaseQueueJobSlot: vi.fn().mockResolvedValue(undefined),
  uiQueueUnreadRows: vi.fn().mockResolvedValue(0),
}));

import {
  acquireMediaItem,
  cancelQueueJob,
  discardArtifact,
  discardTempWorkDir,
} from "../lib/invokeSafe";
import { defaultAppSettings } from "../types/settings";
import type { QueueItem } from "../types/queue";

// Several records are started here: a service on this computer, so nothing asks first (card 138).
const settings = {
  ...defaultAppSettings,
  outputDir: "C:\\out",
  apiBaseUrl: "http://127.0.0.1:1/v1",
};

const row = (id: string, extra: Partial<QueueItem> = {}): QueueItem => ({
  id,
  kind: "url",
  source: `https://youtube.com/watch?v=${id}`,
  displayLabel: `record-${id}`,
  language: null,
  acquire: { status: "pending", attempts: 0 },
  transcribe: { status: "pending", attempts: 0 },
  ...extra,
});

/** Every download hangs until its test ends it. */
const downloads = new Map<string, (error: Error) => void>();

beforeEach(() => {
  vi.clearAllMocks();
  handlers.clear();
  downloads.clear();
  invoke.mockResolvedValue(undefined);
  vi.mocked(acquireMediaItem).mockImplementation(
    ({ jobId }) => new Promise((_, reject) => downloads.set(jobId, reject)),
  );
});

const status = (id: string) => screen.getByTestId(`job-status-${id}`);

async function panel(rows: QueueItem[], persist = vi.fn()) {
  loadUiQueue.mockResolvedValue(rows);
  render(<QueuePanel settings={settings} readinessComplete onPersistSettings={persist} />);
  await screen.findAllByTestId("queue-row");
  return persist;
}

async function running() {
  const user = userEvent.setup();
  await panel([row("a"), row("b")]);
  await user.click(screen.getByTestId("start-queue"));
  await waitFor(() => expect(downloads.has("a")).toBe(true));
  return user;
}

describe("stopping from the screen", () => {
  it("Stop of a record leaves the other records going", async () => {
    const user = await running();
    openRecord("record-a");
    await user.click(screen.getByRole("button", { name: "Stop" }));

    await waitFor(() => expect(cancelQueueJob).toHaveBeenCalled());
    const cancelled = vi.mocked(cancelQueueJob).mock.calls.map(([id]) => String(id));
    expect(cancelled.every((id) => id.startsWith("a"))).toBe(true);

    await act(async () => downloads.get("a")!(new Error("Cancelled")));
    await waitFor(() => expect(downloads.has("b")).toBe(true));
    expect(status("a")).toHaveTextContent("stopped");
    expect(status("b")).not.toHaveTextContent("stopped");
    expect(screen.getByTestId("queue-panel")).toHaveAttribute("data-queue-running", "true");
  });

  it("all three stops are in sight, not hidden under 'More' (card 209, decision 4)", async () => {
    await running();
    openRecord("record-a");
    const group = screen.getByRole("group", { name: "Stop" });
    for (const id of ["stop-all", "stop-downloads", "stop-transcription"]) {
      const button = within(group).getByTestId(id);
      expect(button).toBeVisible();
      expect(button.closest("details")).toBeNull();
    }
  });
});

describe("'Use Firefox' on a refused record", () => {
  it("saves the sign-in choice and repeats nothing", async () => {
    const user = userEvent.setup();
    const persist = await panel([
      row("a", {
        acquire: { status: "error", attempts: 1, detail: "HTTP Error 429: Too Many Requests" },
      }),
    ]);
    openRecord("record-a");
    await user.click(screen.getByRole("button", { name: "Use Firefox" }));

    expect(persist).toHaveBeenCalledOnce();
    expect(persist).toHaveBeenCalledWith({
      ...settings,
      cookiesFromBrowser: "firefox",
      cookiesProfile: null,
    });
    // A retry would release the old files and put the record back in line.
    await act(async () => {});
    expect(status("a")).toHaveTextContent("error");
    expect(acquireMediaItem).not.toHaveBeenCalled();
    expect(discardArtifact).not.toHaveBeenCalled();
    expect(discardTempWorkDir).not.toHaveBeenCalled();
    expect(screen.getByTestId("queue-log")).not.toHaveTextContent(/retry/i);
  });

  it("shows no pale 'Get text' on a failed record", async () => {
    await panel([row("a", { acquire: { status: "error", attempts: 1, detail: "HTTP 403" } })]);
    openRecord("record-a");
    // Nothing to start: no pale button and no words about it (card 101).
    expect(screen.queryByTestId("start-queue")).toBeNull();
  });
});

describe("closing the window while work goes on", () => {
  const ask = async () => {
    await waitFor(() => expect([...handlers.keys()]).toContain("close-while-busy"));
    act(() => handlers.get("close-while-busy")!({ payload: null }));
  };

  it("asks, and 'Stay' changes nothing", async () => {
    const user = await running();
    await ask();
    const dialog = screen.getByRole("dialog");
    expect(dialog).toHaveTextContent("Work is going on");
    await user.click(within(dialog).getByRole("button", { name: "Stay" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(cancelQueueJob).not.toHaveBeenCalled();
    expect(invoke).not.toHaveBeenCalledWith("confirm_close");
  });

  it("'Stop and close' stops everything, then closes", async () => {
    const user = await running();
    await ask();
    await user.click(
      within(screen.getByRole("dialog")).getByRole("button", { name: "Stop and close" }),
    );
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("confirm_close"));
    expect(cancelQueueJob).toHaveBeenCalled();
    await act(async () => downloads.get("a")!(new Error("Cancelled")));
    // The next record is not started on the way out.
    expect(downloads.has("b")).toBe(false);
  });

  // Rust closes without asking when the page stays silent, so the page speaks.
  it("tells Rust that the question is shown, and that 'Stay' was chosen", async () => {
    const user = await running();
    await ask();
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("close_question_shown"));
    expect(invoke).not.toHaveBeenCalledWith("close_question_stay");
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Stay" }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith("close_question_stay"));
  });

  it("tells it again for a question asked a second time", async () => {
    await running();
    await ask();
    await ask();
    await waitFor(() =>
      expect(invoke.mock.calls.filter(([cmd]) => cmd === "close_question_shown")).toHaveLength(2),
    );
  });

  it("says that the window could not be closed", async () => {
    const user = await running();
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "confirm_close") throw "destroy failed";
    });
    await ask();
    await user.click(
      within(screen.getByRole("dialog")).getByRole("button", { name: "Stop and close" }),
    );
    expect(await screen.findByRole("alert")).toHaveTextContent("could not be closed");
  });
});

describe("the videos of a playlist", () => {
  it("marks the video the progress event names", async () => {
    await running();
    act(() =>
      handlers.get("playlist-resolved")!({
        payload: {
          jobId: "a",
          playlistTitle: "Reels",
          subtasks: [1, 2, 3].map((index) => ({
            id: `v${index}`,
            index,
            title: `video ${index}`,
            originalUrl: `https://youtu.be/v${index}`,
          })),
        },
      }),
    );
    act(() =>
      handlers.get("queue-job-progress")!({
        payload: { jobId: "a", phase: "yt-dlp", message: "", subtaskIndex: 2, subtaskTotal: 3 },
      }),
    );
    openRecord("Reels");
    expect(screen.getByTestId("subtask-row-2")).toHaveTextContent("in progress");
    expect(screen.getByTestId("subtask-row-1")).toHaveTextContent("waiting");
    expect(screen.getByTestId("subtask-row-3")).toHaveTextContent("waiting");
  });
});
