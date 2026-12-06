/**
 * Card 06: a transcript that Acquire already wrote (subtitles, vision OCR) must
 * keep its file path in the queue row.
 *
 * The real <QueuePanel/> with the real `invokeSafe` and runners is rendered and
 * only the Tauri transport is replaced (`mockIPC`). The answer of
 * `acquire_media_item` is the recorded Rust output: the Rust test
 * `completed_fixture_for_the_frontend_test_is_what_rust_emits` fails when the
 * file and the serialized `AcquireOutcome::Completed` differ.
 */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import completedWire from "../test-fixtures/acquire-outcome-completed.json?raw";
import { defaultAppSettings } from "../types/settings";
import type { QueueItem } from "../types/queue";
import { QueuePanel } from "./QueuePanel";
import { openRecord } from "../test/records";

const PATH = "C:\\Out\\a.txt";

const WAIT_MS = 3000;

const settings = { ...defaultAppSettings, outputDir: "C:\\Out" };

let saved: QueueItem[][] = [];
let invoked: Array<{ cmd: string; args: unknown }> = [];

async function settle(ms = 30) {
  await act(async () => {
    await new Promise((r) => setTimeout(r, ms));
  });
}

async function click(element: HTMLElement) {
  fireEvent.click(element);
  await settle();
}

const argsOf = (cmd: string) => invoked.find((c) => c.cmd === cmd)?.args;

async function runOneUrl() {
  render(<QueuePanel settings={settings} readinessComplete={true} />);
  await settle();
  fireEvent.change(screen.getByTestId("url-input"), {
    target: { value: "https://example.com/video" },
  });
  await click(screen.getByTestId("add-urls"));
  await click(screen.getByTestId("start-queue"));
  // The first run loads the runners with a dynamic import, which can be slow
  // when the whole suite runs in parallel: wait for the state, not for a delay.
  await waitFor(
    () => expect(screen.getByTestId(/^job-status-/)).toHaveTextContent("done"),
    { timeout: WAIT_MS },
  );
}

beforeEach(() => {
  saved = [];
  invoked = [];
  mockWindows("main");
  mockIPC((cmd, args) => {
    invoked.push({ cmd, args });
    if (cmd === "load_ui_queue_state") return { items: [], disk: {} };
    if (cmd === "acquire_media_item") return JSON.parse(completedWire) as unknown;
    if (cmd === "save_ui_queue") {
      // Snapshot: the panel keeps mutating its item objects in place.
      saved.push(structuredClone((args as { items: QueueItem[] }).items));
    }
    return null;
  });
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

describe("a completed Acquire answer keeps the transcript path", () => {
  it("offers to open the file", async () => {
    await runOneUrl();

    openRecord();
    await click(screen.getByRole("button", { name: "Open text file" }));

    // The opener plugin is imported on first use, which can be slow.
    await waitFor(() => expect(argsOf("plugin:opener|open_path")).toMatchObject({ path: PATH }), {
      timeout: WAIT_MS,
    });
  });

  it("can stop a Brief retry without changing the saved transcript status", async () => {
    const item: QueueItem = {
      id: "brief-retry",
      kind: "url",
      source: "https://example.com/video",
      displayLabel: "brief-retry",
      language: null,
      acquire: { status: "done", attempts: 1 },
      transcribe: { status: "done", attempts: 1 },
      transcriptPath: PATH,
    };
    let stop: (() => void) | undefined;
    mockIPC((cmd, args) => {
      invoked.push({ cmd, args });
      if (cmd === "load_ui_queue_state") return { items: [item], disk: {} };
      if (cmd === "run_brief_for_item") {
        return new Promise<never>((_, reject) => {
          stop = () => reject("Job cancelled");
        });
      }
      if (cmd === "cancel_queue_job" && (args as { jobId: string }).jobId === `${item.id}:brief`) {
        stop?.();
      }
      return null;
    });

    const user = userEvent.setup();
    render(
      <QueuePanel
        settings={{ ...settings, generateBrief: true, geminiApiKey: "test-key" }}
        readinessComplete={true}
      />,
    );
    await screen.findByText("brief-retry");
    openRecord("brief-retry");
    await user.click(screen.getByRole("button", { name: "Make a summary" }));
    // The record is a "summary" one now, and its screen says it in plain words.
    await user.click(await screen.findByRole("button", { name: "Stop the summary" }));
    await waitFor(() => {
      expect(argsOf("run_brief_for_item")).toMatchObject({
        jobId: item.id,
        transcriptPath: PATH,
      });
      expect(argsOf("cancel_queue_job")).toEqual({ jobId: `${item.id}:brief` });
    });
    await user.click(screen.getByRole("button", { name: /^details/i }));
    expect(await screen.findByText(/Brief: cancelled for brief-retry/)).toBeInTheDocument();
    expect(screen.getByTestId(`job-status-${item.id}`)).toHaveTextContent("done");
    expect(screen.getByRole("button", { name: "Make a summary" })).toBeEnabled();
  });

  it.each([
    ["transcript-not-utf8: The transcript is not UTF-8 text", "not saved as UTF-8"],
    ["transcript-too-large: The transcript file is over 5 MB", "larger than 5 MB"],
  ])("explains a refused transcript file in the words of the window: %s", async (refusal, shown) => {
    const item: QueueItem = {
      id: "brief-refused",
      kind: "url",
      source: "https://example.com/video",
      displayLabel: "brief-refused",
      language: null,
      acquire: { status: "done", attempts: 1 },
      transcribe: { status: "done", attempts: 1 },
      transcriptPath: PATH,
    };
    mockIPC((cmd) => {
      if (cmd === "load_ui_queue_state") return { items: [item], disk: {} };
      if (cmd === "run_brief_for_item") return Promise.reject(refusal);
      return null;
    });

    const user = userEvent.setup();
    render(
      <QueuePanel
        settings={{ ...settings, generateBrief: true, geminiApiKey: "test-key" }}
        readinessComplete={true}
      />,
    );
    await screen.findByText("brief-refused");
    openRecord("brief-refused");
    await user.click(screen.getByRole("button", { name: "Make a summary" }));
    await user.click(screen.getByRole("button", { name: /^details/i }));

    await waitFor(() => expect(screen.getByTestId("queue-log")).toHaveTextContent(shown), {
      timeout: WAIT_MS,
    });
    expect(screen.getByTestId("queue-log")).not.toHaveTextContent("transcript-");
  });

  it("offers to show the file in its folder", async () => {
    await runOneUrl();

    openRecord();
    await click(screen.getByRole("button", { name: "Show in folder" }));

    // The opener plugin is imported on first use, which can be slow.
    await waitFor(
      () =>
        expect(argsOf("plugin:opener|reveal_item_in_dir")).toMatchObject({
          paths: [PATH],
        }),
      { timeout: WAIT_MS },
    );
  });

  it("saves the path with the queue row", async () => {
    await runOneUrl();

    // The save is debounced.
    await waitFor(
      () => expect(saved[saved.length - 1]?.[0]?.transcriptPath).toBe(PATH),
      { timeout: WAIT_MS },
    );
  });
});
