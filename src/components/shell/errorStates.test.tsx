/** Card 101: first run, the empty feed, errors from the dictionary, no speech. */
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import "../../i18n";
import type { QueueItem, StageStatus } from "../../types/queue";
import { type AppSettings, defaultAppSettings } from "../../types/settings";
import { QueuePanel } from "../QueuePanel";
import { RecordView } from "./RecordView";

const settings: AppSettings = {
  ...defaultAppSettings,
  outputDir: "C:\\Out",
  transcriptionMode: "localWhisper",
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
let text = "";
let dialogs = 0;

beforeEach(() => {
  stored = [];
  text = "";
  dialogs = 0;
  mockWindows("main");
  mockIPC((cmd) => {
    if (cmd === "load_ui_queue_state") return { items: stored, disk: {} };
    if (cmd === "read_record_text") return text;
    if (cmd === "plugin:dialog|open") {
      dialogs += 1;
      return null;
    }
    return null;
  });
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 30)));
const feed = () => screen.getByRole("complementary", { name: "Records" });

async function open() {
  render(<QueuePanel settings={settings} readinessComplete={true} />);
  await settle();
}

describe("the first run", () => {
  it("shows the switch, the field and two examples of a result", async () => {
    await open();

    expect(screen.getByRole("radio", { name: "Get text" })).toBeChecked();
    expect(screen.getByTestId("url-input")).toBeVisible();
    const examples = screen.getByTestId("examples");
    expect(within(examples).getByRole("heading", { name: "This is what you get" })).toBeVisible();
    expect(within(examples).getAllByRole("article")).toHaveLength(2);
    expect(examples).toHaveTextContent("Tasks");
    // Pictures of a result, not controls.
    expect(within(examples).queryByRole("button")).toBeNull();
  });

  it("gets the text on this computer without any online service", async () => {
    await open();
    fireEvent.change(screen.getByTestId("url-input"), {
      target: { value: "https://youtu.be/abc" },
    });

    expect(screen.getByTestId("start-queue")).toBeEnabled();
    expect(screen.getByTestId("send-line")).toHaveTextContent("the recording is not sent anywhere");
  });

  it("shows no examples once there is a record", async () => {
    stored = [item("pending", "pending")];
    await open();

    expect(screen.queryByTestId("examples")).toBeNull();
  });
});

describe("the empty feed", () => {
  it("says what to do and has one button that does it", async () => {
    await open();

    expect(feed()).toHaveTextContent("Nothing yet");
    expect(feed()).toHaveTextContent("paste a link");
    const buttons = within(feed())
      .getAllByRole("button")
      .filter((b) => !b.classList.contains("feed-close"));
    expect(buttons).toHaveLength(1);
    fireEvent.click(buttons[0]);
    await settle();
    expect(dialogs).toBe(1);
  });
});

type Props = Parameters<typeof RecordView>[0];
function view(row: QueueItem, over: Partial<Props> = {}) {
  const spies = {
    onContinue: vi.fn(),
    onRetry: vi.fn(),
    onRedo: vi.fn(),
    onRemove: vi.fn(),
    onOpenFile: vi.fn(),
    onReveal: vi.fn(),
    onBrief: vi.fn(),
    onCancelBrief: vi.fn(),
    onLanguageChange: vi.fn(),
    onOpenSubtaskLink: vi.fn(),
    onStop: vi.fn(),
    onUseFirefox: vi.fn(),
    onFix: vi.fn(),
    onSwitchLocal: vi.fn(),
    onChooseFolder: vi.fn(),
    onAddAgain: vi.fn(),
  };
  render(
    <RecordView
      item={row}
      progress={undefined}
      primary="retry"
      retryDisabled={false}
      continueDisabled={false}
      briefRunning={false}
      showBrief={false}
      inRun={false}
      signIn={{ cookiesFromBrowser: "none", cookiesProfile: null }}
      settings={settings}
      {...spies}
      {...over}
    />,
  );
  return spies;
}

const failed = (detail: string, stage: "acquire" | "transcribe" = "transcribe") =>
  stage === "acquire"
    ? item("error", "pending", { acquire: { status: "error", attempts: 1, detail } })
    : item("done", "error", { transcribe: { status: "error", attempts: 1, detail } });

const problem = () => screen.getByTestId("record-problem");

describe("an error of a record", () => {
  it.each([
    ["Failed to write: There is not enough space on the disk. (os error 112)", "Retry", "onRetry"],
    ["ffmpeg not found (settings or folder next to app)", "Install", "onFix"],
    ["Choose output folder in Settings", "Choose the folder", "onChooseFolder"],
    ["API key is empty (Settings)", "Open settings", "onSwitchLocal"],
    ["File not found: D:\\a.mp4", "Add the file again", "onAddAgain"],
  ] as const)("%s: the one button is %s", (detail, label, spy) => {
    const spies = view(failed(detail));
    const buttons = within(problem()).getAllByRole("button");
    expect(buttons).toHaveLength(1);
    expect(buttons[0]).toHaveTextContent(label);
    expect(buttons[0]).toHaveClass("primary");
    expect(buttons[0]).toHaveAccessibleDescription(/./);
    fireEvent.click(buttons[0]);
    expect(spies[spy]).toHaveBeenCalledOnce();
  });

  it("keeps Retry under More when the one button is another", () => {
    view(failed("Choose output folder in Settings"));
    const retry = screen.getByRole("button", { name: "Retry this video" });
    expect(retry.closest("details.record-more")).not.toBeNull();
  });

  it("says what happened and what is kept", () => {
    view({
      ...failed("Transcription request failed: error sending request"),
      artifact: { workDir: "x", bytesOnDisk: 1 } as never,
    });
    expect(problem()).toHaveTextContent("No connection");
    expect(problem()).toHaveTextContent("is kept");
    // The words of the program are only in the details.
    const details = problem().querySelector("details")!;
    expect(details).not.toHaveAttribute("open");
    expect(details).toHaveTextContent("error sending request");
  });

  it("has general words and the details for what it does not know", () => {
    view(failed("zzz exploded with key=abc sk-abcdefgh12345678"));
    expect(problem()).toHaveTextContent("This did not work");
    expect(within(problem()).getByText("Details")).toBeVisible();
    expect(problem()).toHaveTextContent("zzz exploded");
    expect(document.body).not.toHaveTextContent("sk-abcdefgh12345678");
  });

  it("hides keys in the details of a refused download too", () => {
    view(failed("HTTP Error 429 https://a.example/?token=SECRET123", "acquire"));
    expect(screen.getByTestId("signin-result")).toBeInTheDocument();
    expect(document.body).not.toHaveTextContent("SECRET123");
  });

  it("says that the graphics card was not used, without calling it an error", () => {
    const spies = view(item("done", "running"), { gpuFallback: true, primary: null });
    const note = screen.getByTestId("record-gpu");
    expect(note).toHaveTextContent("graphics card");
    expect(screen.queryByTestId("record-problem")).toBeNull();
    fireEvent.click(within(note).getByRole("button"));
    expect(spies.onSwitchLocal).toHaveBeenCalledOnce();
  });
});

describe("an empty transcript", () => {
  const empty = item("done", "done", { transcriptPath: "C:\\Out\\a.txt", noSpeech: true });

  it("is told as no speech, with a way on", () => {
    const spies = view(empty, { primary: "open" });

    expect(screen.getByTestId("record-announce")).toHaveTextContent("no speech found");
    expect(screen.getByTestId("record-nospeech")).toHaveTextContent("No speech was found");
    expect(screen.queryByTestId("result-text")).toBeNull();
    expect(document.querySelector(".state-badge")).toHaveClass("state--no_speech");
    const again = screen.getByRole("button", { name: "Try another language" });
    expect(again).toHaveClass("primary");
    fireEvent.click(again);
    expect(spies.onRedo).toHaveBeenCalledOnce();
    fireEvent.click(screen.getByRole("button", { name: "Open file" }));
    expect(spies.onOpenFile).toHaveBeenCalledWith("C:\\Out\\a.txt");
  });

  it("is not a green mark in the feed", async () => {
    stored = [empty];
    await open();

    const row = within(feed()).getByTestId("job-status-a");
    expect(row).toHaveTextContent("no speech found");
    expect(row).toHaveClass("state--no_speech");
  });

  it("is noticed when an older record with an empty file is opened", async () => {
    stored = [item("done", "done", { transcriptPath: "C:\\Out\\a.txt" })];
    text = "[BLANK_AUDIO]\n";
    await open();
    fireEvent.click(within(feed()).getByRole("button", { name: /demo/ }));
    await settle();

    expect(screen.getByTestId("record-nospeech")).toBeInTheDocument();
    expect(within(feed()).getByTestId("job-status-a")).toHaveTextContent("no speech found");
  });
});
