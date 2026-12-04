/** Card 97: the record while it is being worked on. */
import { act, cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import "../../i18n";
import type { JobProgressSnapshot, QueueItem, StageStatus } from "../../types/queue";
import { RecordView } from "./RecordView";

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

type Props = Parameters<typeof RecordView>[0];
const handlers = () => ({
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
});

function view(row: QueueItem, over: Partial<Props> = {}) {
  const spies = handlers();
  const props: Props = {
    item: row,
    progress: undefined,
    primary: null,
    retryDisabled: false,
    continueDisabled: false,
    briefRunning: false,
    showBrief: false,
    inRun: false,
    signIn: { cookiesFromBrowser: "none", cookiesProfile: null },
    ...spies,
    ...over,
  };
  const result = render(<RecordView {...props} />);
  return {
    spies,
    update: (next: Partial<Props>) => result.rerender(<RecordView {...props} {...next} />),
  };
}

const progress = (phase: string, more: Partial<JobProgressSnapshot> = {}) => ({
  phase,
  message: "",
  ...more,
});
const stageName = () => screen.getByTestId("processing-stage");
const bar = () => screen.getByRole("progressbar");
const announced = () => screen.getByTestId("record-announce");

afterEach(cleanup);

describe("the stages in words", () => {
  it.each([
    ["running", "pending", "yt-dlp", "Downloading"],
    ["running", "pending", "ffmpeg", "Preparing audio"],
    ["done", "running", "transcribe", "Transcribing"],
    ["done", "running", "whisper", "Transcribing"],
    ["done", "running", "brief-doc", "Writing the summary"],
  ] as const)("%s/%s, %s: %s", (acquire, transcribe, phase, words) => {
    view(item(acquire, transcribe), { progress: progress(phase), inRun: true });
    expect(stageName()).toHaveTextContent(words);
  });

  it("shows percent and part when known, and never an estimate", () => {
    view(item("running", "pending"), {
      progress: progress("yt-dlp", {
        message: "40% of 45MiB at 1MiB/s ETA 00:30",
        subtaskPercent: 40,
        subtaskIndex: 2,
        subtaskTotal: 5,
      }),
    });
    expect(bar()).toHaveAttribute("aria-valuenow", "40");
    expect(screen.getByTestId("queue-progress-row")).toHaveTextContent("40%");
    expect(screen.getByTestId("queue-progress-row")).toHaveTextContent("part 2 of 5");
    expect(document.body).not.toHaveTextContent(/ETA|MiB|yt-dlp/);
  });

  it("reads the percent of the local recognition and the track of a transcription", () => {
    const { update } = view(item("done", "running"), {
      progress: progress("whisper", { message: "Local Whisper: 35%" }),
    });
    expect(bar()).toHaveAttribute("aria-valuenow", "35");
    update({
      progress: progress("transcribe", {
        message: "Transcribing track 2/3 (splitting if file is large)…",
      }),
    });
    expect(screen.getByTestId("queue-progress-row")).toHaveTextContent("part 2 of 3");
  });

  it("says only that work goes on when nothing is known", () => {
    view(item("done", "running"), { progress: undefined });
    expect(bar()).not.toHaveAttribute("aria-valuenow");
    expect(screen.getByTestId("queue-progress-row")).toHaveTextContent("Work in progress");
  });
});

describe("every state of a record", () => {
  const states: StageStatus[] = [
    "pending",
    "waiting",
    "running",
    "done",
    "error",
    "unsupported",
    "cancelled",
  ];
  it.each(states.flatMap((a) => states.map((t) => [a, t] as const)))("%s/%s is shown", (a, t) => {
    view(item(a, t));
    expect(screen.getByTestId("record-title")).toHaveTextContent("demo");
    expect(announced().textContent).not.toBe("");
  });

  it("survives a state and a phase it does not know", () => {
    view(item("exotic" as StageStatus, "odd" as StageStatus), {
      progress: progress("brand-new-phase"),
    });
    expect(screen.getByTestId("record-title")).toHaveTextContent("demo");
  });

  it("an unknown phase while running is plain work", () => {
    view(item("done", "running"), { progress: progress("brand-new-phase") });
    expect(stageName()).toHaveTextContent("Transcribing");
  });

  it("does not paint a stopped record as an error", () => {
    view(item("cancelled", "pending"));
    expect(screen.queryByTestId("record-problem")).toBeNull();
    expect(document.querySelector(".state-badge")).toHaveClass("state--cancelled");
    expect(document.querySelector(".state--error")).toBeNull();
    expect(announced()).toHaveTextContent(/stopped/i);
  });
});

describe("announcements", () => {
  it("speaks on a new stage and each quarter, not on each percent", () => {
    const { update } = view(item("running", "pending"), {
      progress: progress("yt-dlp", { subtaskPercent: 0 }),
    });
    const region = announced();
    expect(region).toHaveAttribute("aria-live", "polite");
    const heard = new Set<string>();
    for (let percent = 0; percent <= 100; percent += 1) {
      act(() => update({ progress: progress("yt-dlp", { subtaskPercent: percent }) }));
      heard.add(region.textContent ?? "");
    }
    expect(heard.size).toBe(5);
    // The moving number is not inside a live region.
    expect(screen.getByTestId("queue-progress-row").closest("[aria-live], [role=status]")).toBeNull();
  });
});

describe("stopping", () => {
  it("stops this record and says a download starts over", async () => {
    const { spies } = view(item("running", "pending"), { inRun: true });
    expect(document.body).toHaveTextContent("the download will start from the beginning");
    await userEvent.click(screen.getByRole("button", { name: "Stop" }));
    expect(spies.onStop).toHaveBeenCalledOnce();
  });

  it("says a transcription can be continued", () => {
    view(item("done", "running", { artifact: { workDir: "x", bytesOnDisk: 1 } as never }), {
      inRun: true,
    });
    expect(document.body).toHaveTextContent("You can continue at any time");
  });

  it("after the stop tells what Continue will do", () => {
    view(item("cancelled", "pending"));
    expect(document.body).toHaveTextContent("Continue will start the download from the beginning");
    cleanup();
    view(item("done", "cancelled", { artifact: { workDir: "x", bytesOnDisk: 1 } as never }));
    expect(document.body).toHaveTextContent("You can continue at any time");
  });

  it("offers no Stop for a record the run does not hold", () => {
    view(item("pending", "pending"));
    expect(screen.queryByRole("button", { name: "Stop" })).toBeNull();
  });
});

describe("a playlist", () => {
  const sub = (index: number, status: string, reason?: string) => ({
    id: `s${index}`,
    index,
    title: `video ${index}`,
    originalUrl: `https://youtu.be/${index}`,
    status: status as never,
    reason,
  });
  const row = (n: number) => screen.getByTestId(`subtask-row-${n}`);

  it("puts the state of each video on its own row", () => {
    view(
      item("done", "running", {
        subtasks: [
          sub(1, "done"),
          sub(2, "running"),
          sub(3, "pending"),
          sub(4, "error", "HTTP Error 429: Too Many Requests"),
          sub(5, "skipped", "already done"),
        ],
      }),
      { inRun: true },
    );
    expect(row(1)).toHaveTextContent("done");
    expect(row(2)).toHaveTextContent("in progress");
    expect(row(3)).toHaveTextContent("waiting");
    expect(row(4)).toHaveTextContent("error");
    expect(row(4)).toHaveTextContent("asks to slow down");
    expect(row(4)).not.toHaveTextContent("429");
    expect(row(5)).toHaveTextContent("made earlier");
  });

  it("calls the unfinished videos of a stopped record stopped, not failed", () => {
    view(item("done", "cancelled", { subtasks: [sub(1, "done"), sub(2, "pending")] }));
    expect(row(2)).toHaveTextContent("stopped");
    expect(row(2).className).not.toContain("error");
    expect(within(row(1)).getByText("done")).toBeInTheDocument();
  });
});

describe("what else the record says", () => {
  it("explains what will not be written, without code words", () => {
    view(
      item("done", "done", {
        reasons: [
          { field: "generateBrief", reasonCode: "browserWhisper" },
          { field: "keepMediaInfo", reasonCode: "visionInput" },
          { field: "someNewField", reasonCode: "someNewReason" },
        ],
      }),
    );
    const note = screen.getByTestId("record-not-applied");
    expect(note).toHaveTextContent("the summary");
    expect(note).toHaveTextContent("inside the app");
    expect(note).toHaveTextContent("images and documents");
    expect(note).not.toHaveTextContent(/generateBrief|browserWhisper|visionInput|someNew|json/);
  });

  it("says the text is ready when only the summary failed", () => {
    view(item("done", "done", { summaryIssue: "summaryFailed", transcriptPath: "C:\\Out\\a.txt" }));
    expect(document.body).toHaveTextContent("The text is ready, but the summary did not work");
    expect(screen.queryByTestId("record-problem")).toBeNull();
  });

  const refused = (detail: string): QueueItem => ({
    ...item("error", "pending"),
    acquire: { status: "error", attempts: 1, detail },
  });

  it.each(["HTTP Error 429: Too Many Requests", "Sign in to confirm you're not a bot"])(
    "offers Firefox when the site turns the download away: %s",
    async (detail) => {
      const { spies } = view(refused(detail));
      const block = screen.getByTestId("signin-result");
      expect(spies.onUseFirefox).not.toHaveBeenCalled();
      await userEvent.click(within(block).getByRole("button", { name: "Use Firefox" }));
      expect(spies.onUseFirefox).toHaveBeenCalledWith({
        cookiesFromBrowser: "firefox",
        cookiesProfile: null,
      });
      expect(spies.onRetry).not.toHaveBeenCalled();
    },
  );

  it("offers no browser for a refusal of the transcription service", () => {
    view({
      ...item("done", "error"),
      transcribe: { status: "error", attempts: 1, detail: "Transcription API error 429" },
    });
    expect(screen.queryByTestId("signin-result")).toBeNull();
  });
});
