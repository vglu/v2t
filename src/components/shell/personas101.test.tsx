/** Card 101, what the two personas could not understand. */
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import "../../i18n";
import type { QueueItem, StageStatus } from "../../types/queue";
import { type AppSettings, defaultAppSettings } from "../../types/settings";
import { QueuePanel } from "../QueuePanel";

const settings: AppSettings = {
  ...defaultAppSettings,
  outputDir: "C:\\Out",
  transcriptionMode: "localWhisper",
  // As Rust writes it for a new install.
  onboardingCompleted: false,
};

const item = (
  acquire: StageStatus,
  transcribe: StageStatus,
  extra: Partial<QueueItem> = {},
): QueueItem => ({
  id: "a",
  kind: "url",
  source: "https://youtube.com/watch?v=demo",
  displayLabel: "demo",
  language: null,
  acquire: { status: acquire, attempts: 1 },
  transcribe: { status: transcribe, attempts: 1 },
  ...extra,
});

let stored: QueueItem[] = [];

beforeEach(() => {
  stored = [];
  localStorage.clear();
  mockWindows("main");
  mockIPC((cmd) => {
    if (cmd === "load_ui_queue_state") {
      const disk = { artifact: "present", browser: "none", briefVideoOutsideWorkDir: false };
      return { items: stored, disk: Object.fromEntries(stored.map((it) => [it.id, disk])) };
    }
    if (cmd === "read_record_text") return "";
    return null;
  });
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 30)));

async function open(over: Partial<AppSettings> = {}) {
  render(
    <QueuePanel
      settings={{ ...settings, ...over }}
      readinessComplete={true}
      onOpenEngineSettings={() => {}}
    />,
  );
  await settle();
}

async function openRecord(row: QueueItem, over: Partial<AppSettings> = {}) {
  stored = [row];
  await open(over);
  fireEvent.click(
    within(screen.getByRole("complementary", { name: "Records" })).getByRole("button", {
      name: /demo/,
    }),
  );
  await settle();
}

const failed = (detail: string, extra: Partial<QueueItem> = {}) =>
  item("done", "error", { transcribe: { status: "error", attempts: 1, detail }, ...extra });
const problem = () => screen.getByTestId("record-problem");

describe("the first run and the empty feed", () => {
  it("greets on the very first run, with one example next to the field", async () => {
    await open();

    expect(screen.getByRole("heading", { level: 2 })).toHaveTextContent(
      "Paste a link or drop a file",
    );
    const examples = screen.getByTestId("examples");
    expect(within(examples).getAllByRole("article")).toHaveLength(1);
    expect(examples).toHaveTextContent("Text from a video");
    expect(examples.previousElementSibling).toHaveClass("url-field");
  });

  it("shows the example of a call only when the summary is chosen", async () => {
    await open();
    fireEvent.click(screen.getByRole("radio", { name: "Summary" }));

    const cards = within(screen.getByTestId("examples")).getAllByRole("article");
    expect(cards).toHaveLength(2);
    expect(cards[1]).toHaveTextContent("Summary of a call");
  });

  it("is not a first run once there have been records", async () => {
    stored = [item("pending", "pending")];
    await open();
    cleanup();
    stored = [];
    await open();

    expect(screen.getByRole("heading", { level: 2 })).toHaveTextContent(
      "Nothing here yet. Add your first record",
    );
    expect(screen.queryByTestId("examples")).toBeNull();
  });
});

describe("the add screen", () => {
  it("says under each of the two ways what it gives", async () => {
    await open();

    expect(screen.getByRole("radio", { name: "Get text" })).toHaveAccessibleDescription(
      "Only the text of the recording",
    );
    expect(screen.getByRole("radio", { name: "Summary" })).toHaveAccessibleDescription(
      /summary, decisions and tasks; the text is sent to the service you chose/,
    );
  });

  it("says in one sentence where the text of a summary goes", async () => {
    await open({ geminiApiKey: "made-up" });
    fireEvent.click(screen.getByRole("radio", { name: "Summary" }));

    const line = screen.getByTestId("send-line");
    expect(line).toHaveTextContent("for the summary, the text");
    expect(line).not.toHaveTextContent("not sent anywhere");
  });

  it("has one control to choose files or a folder", async () => {
    await open();

    const choose = screen.getByRole("group", { name: "Choose files or a folder" });
    expect(within(choose).getAllByRole("button")).toHaveLength(2);
  });
});

describe("a failed record", () => {
  it("has no pale Get text with nothing to start", async () => {
    await openRecord(failed("zzz"));

    expect(screen.queryByTestId("start-queue")).toBeNull();
    expect(screen.queryByTestId("start-off")).toBeNull();
  });

  it.each([
    ["Transcription API error 401: nope", { transcriptionMode: "httpApi", apiKey: "k", apiBaseUrl: "https://api.openai.com/v1" }, "The service OpenAI did not accept the key"],
    ["Brief generation failed: Gemini error 403 Forbidden: API key not valid", {}, "The service Gemini did not accept the key"],
    ["Brief generation failed: Choose the service for Brief / FDD in Settings → Brief / FDD.", {}, "The summary service is not set up"],
  ] as const)("names the service: %s", async (detail, over, words) => {
    await openRecord(failed(detail), over);

    expect(problem()).toHaveTextContent(words);
    const buttons = within(problem()).getAllByRole("button");
    expect(buttons.map((b) => b.textContent)).toEqual(["Open settings", "↻ Retry"]);
    expect(buttons[0]).toHaveClass("primary");
    expect(problem()).toHaveTextContent("then press “Retry”");
    expect(document.querySelector("details.record-more")).toBeNull();
  });

  it("says the work goes on from what is saved when the disk was full", async () => {
    await openRecord(
      failed("not enough space (os error 112)", {
        artifact: { workDir: "x", bytesOnDisk: 1 } as never,
      }),
    );

    expect(problem()).toHaveTextContent("Free some space on drive C:");
    expect(problem()).toHaveTextContent("not from the beginning");
  });

  it("says it starts over when nothing was saved", async () => {
    await openRecord(
      item("error", "pending", {
        acquire: { status: "error", attempts: 1, detail: "No space left on device" },
      }),
    );

    expect(problem()).toHaveTextContent("starts from the beginning");
  });

  it("says the word of the state once", async () => {
    await openRecord(failed("zzz"));

    const row = screen.getByTestId("job-status-a");
    expect(row).toHaveClass("sr-only");
  });
});

describe("no speech", () => {
  const silent = item("done", "done", {
    transcriptPath: "C:\\Out\\a.txt",
    noSpeech: true,
    transcribe: { status: "done", attempts: 1, detail: "Saved: C:\\Out\\a.txt" },
  });

  it("names the cause and does not offer the empty file", async () => {
    await openRecord(silent);

    const block = screen.getByTestId("record-nospeech");
    expect(block).toHaveTextContent("only music or silence, or the wrong language");
    expect(block).not.toHaveTextContent("stays on disk");
    expect(within(block).getByText("Details")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Open text file" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Show in folder" })).toBeNull();
  });
});
