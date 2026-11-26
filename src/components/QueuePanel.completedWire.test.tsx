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
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import completedWire from "../test-fixtures/acquire-outcome-completed.json?raw";
import { defaultAppSettings } from "../types/settings";
import type { QueueItem } from "../types/queue";
import { QueuePanel } from "./QueuePanel";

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
    if (cmd === "load_ui_queue") return [];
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

    await click(screen.getByRole("button", { name: "Open file" }));

    expect(argsOf("plugin:opener|open_path")).toMatchObject({ path: PATH });
  });

  it("offers to show the file in its folder", async () => {
    await runOneUrl();

    await click(screen.getByRole("button", { name: "Show in folder" }));

    expect(argsOf("plugin:opener|reveal_item_in_dir")).toMatchObject({
      paths: [PATH],
    });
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
