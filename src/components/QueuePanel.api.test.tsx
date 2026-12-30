/** Card 220: the jobs of the REST API are records of the same list. */
import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ApiJobView } from "../lib/apiJobs";
import { clearAll, clearDone, openRecord } from "../test/records";
import { type AppSettings, defaultAppSettings } from "../types/settings";
import { QueuePanel } from "./QueuePanel";

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ onDragDropEvent: async () => () => {} }),
}));

const local: AppSettings = {
  ...defaultAppSettings,
  outputDir: "C:\\Out",
  transcriptionMode: "localWhisper",
};

const job = (id: string, over: Partial<ApiJobView> = {}): ApiJobView => ({
  id,
  status: "queued",
  createdAt: "2026-12-28T10:00:00.000000001Z",
  updatedAt: "2026-12-28T10:00:00.000000001Z",
  source: `D:\\api\\${id}.mp4`,
  sourceKind: "file",
  displayLabel: `D:\\api\\${id}.mp4`,
  ...over,
});
const later = "2026-12-28T10:00:05Z";

let listed: ApiJobView[] = [];
let invoked: Array<{ cmd: string; args: Record<string, unknown> }> = [];

const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 250)));
const calls = (cmd: string) => invoked.filter((c) => c.cmd === cmd).map((c) => c.args);
const click = async (el: Element) => {
  fireEvent.click(el);
  await settle();
};
const rows = () => screen.queryAllByTestId("queue-row");
const tell = async (view: ApiJobView) => {
  await act(() => emit("api-job-changed", view));
  await settle();
};

beforeEach(() => {
  listed = [];
  invoked = [];
  localStorage.clear();
  mockWindows("main");
  mockIPC(
    (cmd, args) => {
      invoked.push({ cmd, args: (args ?? {}) as Record<string, unknown> });
      if (cmd === "load_ui_queue_state") return { items: [], disk: {} };
      if (cmd === "api_jobs_list") return listed;
      if (cmd === "pending_sends") return [];
      return null;
    },
    { shouldMockEvents: true },
  );
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

async function open() {
  const view = render(<QueuePanel settings={local} readinessComplete={true} />);
  await settle();
  return view;
}

describe("REST jobs in the list of records", () => {
  it("shows a job submitted before the window opened, marked API and waiting", async () => {
    listed = [job("first")];
    await open();
    expect(rows()).toHaveLength(1);
    expect(rows()[0]).toHaveTextContent("first");
    expect(rows()[0]).toHaveTextContent("API");
    expect(rows()[0]).toHaveTextContent("waiting");
  });

  it("shows a job submitted while the window is open", async () => {
    await open();
    expect(rows()).toHaveLength(0);
    await tell(job("fresh"));
    expect(rows()).toHaveLength(1);
    expect(rows()[0]).toHaveTextContent("fresh");
  });

  it("shows the stage and how far a download is", async () => {
    listed = [job("talk")];
    await open();
    await tell(
      job("talk", {
        status: "running",
        updatedAt: later,
        progress: { phase: "download", message: "Downloading ffmpeg", subtaskPercent: 40 },
      }),
    );
    openRecord("talk");
    await settle();
    expect(screen.getByTestId("processing-stage")).toHaveTextContent("Downloading");
    expect(screen.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "40");
    expect(screen.queryByTestId("start-queue")).toBeNull();
  });

  it("does not go back to an older state", async () => {
    await open();
    await tell(job("a", { status: "done", updatedAt: later, transcriptPath: "C:\\Out\\a.txt" }));
    await tell(job("a", { status: "running" }));
    expect(rows()[0]).toHaveTextContent("done");
  });

  it("cancels a job from its screen", async () => {
    listed = [job("a", { status: "running", progress: { phase: "whisper", message: "x" } })];
    await open();
    openRecord("a");
    await settle();
    await click(screen.getByRole("button", { name: "Stop" }));
    expect(calls("cancel_queue_job")).toEqual([{ jobId: "a" }]);
  });

  it("shows a failed, a cancelled and an interrupted job, with no retry", async () => {
    listed = [
      job("bad", { status: "failed", error: "ffmpeg exploded" }),
      job("off", { status: "cancelled", error: "Cancelled" }),
      job("cut", { status: "interrupted" }),
    ];
    await open();
    expect(rows()[0]).toHaveTextContent("error");
    expect(rows()[1]).toHaveTextContent("stopped");
    expect(rows()[2]).toHaveTextContent("error");
    openRecord("bad");
    await settle();
    expect(screen.getByTestId("record-problem")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /retry/i })).toBeNull();
    openRecord("off");
    await settle();
    expect(screen.queryByRole("button", { name: "Continue" })).toBeNull();
  });

  it("offers the folder of a finished job, and a removed one stays removed", async () => {
    listed = [job("a", { status: "done", transcriptPath: "C:\\Out\\a.txt" })];
    const view = await open();
    await click(within(rows()[0]).getByRole("button", { name: "Actions for this record" }));
    expect(screen.getByRole("button", { name: "Open folder" })).toBeInTheDocument();
    clearDone();
    await settle();
    expect(rows()).toHaveLength(0);
    view.unmount();
    await open();
    expect(rows()).toHaveLength(0);
  });

  it("does not clear a job that is still going", async () => {
    listed = [job("w"), job("f", { status: "failed", error: "x" })];
    await open();
    clearAll();
    await settle();
    expect(rows()).toHaveLength(1);
    expect(rows()[0]).toHaveTextContent("w");
  });

  it("never stores them in the queue of the window", async () => {
    listed = [job("a")];
    await open();
    await act(() => new Promise<void>((r) => setTimeout(r, 500)));
    for (const args of calls("save_ui_queue")) expect(args.items).toEqual([]);
  });

  it("shows a batch of hundreds as one job with its queue, and cancels the rest", async () => {
    listed = Array.from({ length: 200 }, (_, i) =>
      job(`p${i}`, {
        batchId: "b1",
        status: i < 10 ? "done" : i < 12 ? "running" : "queued",
      }),
    );
    await open();
    expect(rows()).toHaveLength(1);
    expect(rows()[0]).toHaveTextContent("API");
    expect(rows()[0]).toHaveTextContent("10 of 200 done");
    expect(screen.getByTestId("api-queue")).toHaveTextContent(
      "In work: 2 · waiting: 188 · done: 10",
    );
    openRecord();
    await settle();
    expect(screen.getByTestId("job-screen")).toBeInTheDocument();
    expect(screen.queryByTestId("job-start")).toBeNull();
    await click(screen.getByTestId("job-stop"));
    expect(calls("cancel_queue_job")).toHaveLength(190);
  });

  it("says that deleting a running job cancels it, on its screen and in the list", async () => {
    listed = [job("a", { status: "running" })];
    await open();
    openRecord("a");
    await settle();
    await click(screen.getByRole("button", { name: "Delete record…" }));
    const dialog = screen.getByRole("dialog");
    expect(dialog).toHaveTextContent("The work in progress will be stopped.");
    await click(within(dialog).getByRole("button", { name: "Cancel" }));

    await click(within(rows()[0]).getByRole("button", { name: "Actions for this record" }));
    await click(screen.getByRole("button", { name: "Delete…" }));
    expect(screen.getByRole("dialog")).toHaveTextContent("The work in progress will be stopped.");
    await click(within(screen.getByRole("dialog")).getByRole("button", { name: "Delete" }));
    expect(calls("cancel_queue_job")).toEqual([{ jobId: "a" }]);
  });

  it("says nothing of stopping for a finished job", async () => {
    listed = [job("a", { status: "failed", error: "x" })];
    await open();
    openRecord("a");
    await settle();
    await click(screen.getByRole("button", { name: "Delete record…" }));
    expect(screen.getByRole("dialog")).not.toHaveTextContent("will be stopped");
  });

  it("tells who can repeat a failed job, not to press a button that is not there", async () => {
    listed = [job("bad", { status: "failed", error: "ffmpeg exploded" })];
    await open();
    openRecord("bad");
    await settle();
    const problem = screen.getByTestId("record-problem");
    expect(problem).toHaveTextContent("Send the job again through the API.");
    expect(problem).not.toHaveTextContent(/try once more|try again|press/i);
  });
});
