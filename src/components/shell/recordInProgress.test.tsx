/** Card 209: a record in progress, stopped or failed (steps, language, attention). */
import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import "../../i18n";
import type { JobProgressSnapshot, QueueItem, StageStatus } from "../../types/queue";
import { defaultAppSettings } from "../../types/settings";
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
  };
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
    settings: defaultAppSettings,
    ...spies,
    ...over,
  };
  render(<RecordView {...props} />);
  return spies;
}
const progress = (phase: string, more: Partial<JobProgressSnapshot> = {}) => ({
  phase,
  message: "",
  ...more,
});

afterEach(cleanup);

describe("the steps of the work", () => {
  const stepNames = () =>
    within(screen.getByTestId("work-steps"))
      .getAllByRole("listitem")
      .map((li) => li.getAttribute("data-step"));

  it("go Download, Recognise, Summary when a summary is wanted", () => {
    view(item("running", "pending", { scenario: "summary" }), {
      progress: progress("yt-dlp", { subtaskPercent: 40, message: "" }),
      inRun: true,
    });
    expect(stepNames()).toEqual(["download", "recognise", "summary"]);
  });

  it("have no summary step for a plain text", () => {
    view(item("running", "pending", { scenario: "text" }), {
      progress: progress("yt-dlp"),
      inRun: true,
    });
    expect(stepNames()).toEqual(["download", "recognise"]);
  });

  it("mark the current one, with its percent under it", () => {
    view(item("done", "running", { scenario: "summary" }), {
      progress: progress("whisper", { subtaskPercent: 55, message: "" }),
      inRun: true,
    });
    const steps = within(screen.getByTestId("work-steps")).getAllByRole("listitem");
    const current = steps.filter((li) => li.getAttribute("aria-current") === "step");
    expect(current.map((li) => li.getAttribute("data-step"))).toEqual(["recognise"]);
    // The percent of the current step is the line right under the row.
    expect(screen.getByTestId("queue-progress-row")).toHaveTextContent("55%");
    expect(steps[0]).toHaveAttribute("data-state", "done");
    expect(steps[2]).toHaveAttribute("data-state", "next");
  });

  it("show the summary as current while the summary is written", () => {
    view(item("done", "done", { scenario: "summary" }), {
      briefRunning: true,
      progress: progress("brief-doc"),
    });
    const current = screen
      .getAllByRole("listitem")
      .filter((li) => li.getAttribute("aria-current") === "step");
    expect(current.map((li) => li.getAttribute("data-step"))).toEqual(["summary"]);
  });

  it("say once that the window may stay open but not be closed", () => {
    view(item("running", "pending"), { progress: progress("yt-dlp"), inRun: true });
    expect(screen.getAllByTestId("work-hint")).toHaveLength(1);
  });

  it("are not shown for a record that is not worked on", () => {
    view(item("pending", "pending"));
    expect(screen.queryByTestId("work-steps")).toBeNull();
  });
});

describe("the language", () => {
  const select = () => screen.getByRole("combobox");

  it.each([
    ["prepared", item("pending", "pending")],
    ["queued", item("waiting", "pending")],
  ])("can be changed while the record is %s", (_n, row) => {
    view(row);
    expect(select()).toBeEnabled();
  });

  it.each([
    ["downloading", item("running", "pending")],
    ["recognising", item("done", "running")],
    ["waiting for recognition", item("done", "pending")],
    ["failed", item("error", "pending", { acquire: { status: "error", attempts: 1, detail: "x" } })],
  ])("is fixed once the record has started: %s", (_n, row) => {
    view(row);
    expect(select()).toBeDisabled();
  });
});

describe("the language of a stopped record", () => {
  it("is not shown at all: a row nobody can change is only noise", () => {
    view(item("cancelled", "pending"));
    expect(screen.queryByRole("combobox")).toBeNull();
  });
});

describe("attention", () => {
  it("a failure is Needs attention, with Retry", async () => {
    const user = userEvent.setup();
    const spies = view(
      item("error", "pending", {
        acquire: { status: "error", attempts: 1, detail: "HTTP Error 500" },
      }),
    );
    expect(document.querySelector(".state-badge")).toHaveTextContent("Needs attention");
    const retry = screen.getAllByRole("button", { name: /Retry/ })[0];
    await user.click(retry);
    expect(spies.onRetry).toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: "Continue" })).toBeNull();
  });

  it("a stop is Needs attention, with Continue", async () => {
    const user = userEvent.setup();
    const spies = view(item("cancelled", "pending"));
    expect(document.querySelector(".state-badge")).toHaveTextContent("Needs attention");
    await user.click(screen.getByRole("button", { name: "Continue" }));
    expect(spies.onContinue).toHaveBeenCalled();
  });
});
