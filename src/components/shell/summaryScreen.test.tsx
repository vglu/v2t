/** Card 99: the screen of a finished "summary" record. */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import i18n from "../../i18n";
import { row, settings as base } from "../../lib/queueLifecycle/testPorts";
import type { QueueItem } from "../../types/queue";
import { QueuePanel } from "../QueuePanel";
import { processingOf } from "./processing";

const settings = { ...base, geminiApiKey: "made-up" };
const PATH = "C:\\Out\\talk.txt";
const DATA = "C:\\Out\\talk.brief.json";
const PDF = "C:\\Out\\talk.brief.pdf";
const MD = "C:\\Out\\talk.brief.md";
const TEXT = "Hello everyone.\n\nWe ship on Friday.\n\nAnna checks the installer.\n";
const TIMED = [
  "WEBVTT",
  "",
  "00:00:01.000 --> 00:00:04.000",
  "Hello everyone.",
  "",
  "00:12:30.000 --> 00:12:40.000",
  "We ship on Friday.",
  "",
  "00:20:00.000 --> 00:20:09.000",
  "Anna checks the installer.",
  "",
].join("\n");
const CLIPBOARD = "Release call\n\nSummary\nWe ship.\n\nTasks\n- Check the installer";

const result = (incomplete: Record<string, unknown> = {}) => ({
  version: 1,
  kind: "brief",
  title: "Release call",
  date: "2026-12-05",
  summary: "The team agreed on the release.",
  purpose: "",
  decisions: [{ text: "Ship on Friday", time: "00:12:34" }],
  tasks: [
    { description: "Check the installer", assignee: "Anna", deadline: "Thursday", time: "00:20:05" },
    { description: "Write the notes", assignee: null, deadline: null, time: null },
  ],
  openQuestions: [{ text: "Who tells the users?", time: null }],
  madeBy: { provider: "gemini", model: "gemini-test", host: "generativelanguage.googleapis.com" },
  incomplete: {
    withoutFrames: false,
    transcriptGaps: false,
    note: null,
    missingParts: [],
    ...incomplete,
  },
});

let invoked: Array<{ cmd: string; args: unknown }> = [];
let stored: QueueItem[] = [];
let found: unknown;
let data: unknown;
let sends: unknown[] = [];
let writeText = vi.fn(async (_text: string) => {});

const done = (extra: Partial<QueueItem> = {}) =>
  row("talk", "done", "done", { transcriptPath: PATH, scenario: "summary", ...extra });
const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 30)));
const asked = () => invoked.map((c) => c.cmd);

beforeEach(() => {
  invoked = [];
  stored = [done()];
  found = { data: DATA, pdf: PDF, markdown: MD, timed: TIMED };
  data = result();
  sends = [];
  writeText = vi.fn(async (_text: string) => {});
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
  mockWindows("main");
  mockIPC((cmd, args) => {
    invoked.push({ cmd, args });
    if (cmd === "load_ui_queue_state") return { items: stored, disk: {} };
    if (cmd === "read_record_text") return TEXT;
    if (cmd === "find_brief_result") return found;
    if (cmd === "read_brief_result") return data;
    if (cmd === "brief_result_clipboard") return CLIPBOARD;
    if (cmd === "pending_sends") return sends;
    if (cmd === "run_brief_for_item") return PDF;
    return null;
  });
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  await i18n.changeLanguage("en");
});

const onFix = vi.fn();

async function open(panelSettings = settings) {
  render(<QueuePanel settings={panelSettings} readinessComplete={true} onFix={onFix} />);
  await settle();
  const feed = screen.getByRole("complementary", { name: /Records|Записи/ });
  fireEvent.click(within(feed).getByRole("button", { name: /talk/ }));
  await settle();
}

const button = (name: string | RegExp) => screen.getByRole("button", { name });
const mains = () => screen.getAllByRole("button").filter((b) => b.classList.contains("primary"));
const summary = () => screen.getByTestId("summary-result");

describe("a summary being written", () => {
  it.each(["Part 2 of 5…", "Choosing moments: part 2 of 5…"])("names the part from %s", (message) => {
    const progress = { phase: "brief-part", message };
    expect(processingOf(done(), progress, true)).toEqual({
      stage: "summarising",
      percent: undefined,
      part: { n: 2, total: 5 },
    });
  });
});

describe("a finished summary record", () => {
  it("shows every section, with nothing made up for a task", async () => {
    await open();

    expect(invoked).toContainEqual({
      cmd: "find_brief_result",
      args: { transcriptPath: PATH },
    });
    expect(invoked).toContainEqual({ cmd: "read_brief_result", args: { path: DATA } });
    for (const heading of ["In short", "Decisions", "Tasks", "Open questions"]) {
      expect(within(summary()).getByRole("heading", { name: heading })).toBeInTheDocument();
    }
    expect(summary()).toHaveTextContent("The team agreed on the release.");
    expect(summary()).toHaveTextContent("Ship on Friday");
    expect(summary()).toHaveTextContent("Who tells the users?");
    const tasks = within(summary()).getAllByTestId("summary-task");
    expect(tasks[0]).toHaveTextContent("Who: Anna");
    expect(tasks[0]).toHaveTextContent("Due: Thursday");
    expect(tasks[1]).toHaveTextContent("Who: not stated");
    expect(tasks[1]).toHaveTextContent("Due: not stated");
  });

  it("has one main button that puts the whole summary on the clipboard", async () => {
    await open();
    expect(mains()).toEqual([button("Copy summary")]);
    expect(invoked).toContainEqual({ cmd: "brief_result_clipboard", args: { path: DATA } });

    fireEvent.click(button("Copy summary"));
    await settle();

    expect(writeText).toHaveBeenCalledWith(CLIPBOARD);
    expect(button(/Copied/)).toHaveTextContent("✓ Copied");
  });

  it("says where the documents are and who made them", async () => {
    await open();
    expect(button("Open PDF")).toBeEnabled();
    expect(button("Open Markdown")).toBeEnabled();
    expect(summary()).toHaveTextContent("talk.brief.pdf");
    expect(summary()).toHaveTextContent("talk.brief.md");
    expect(summary()).toHaveTextContent("C:\\Out");
    expect(summary()).toHaveTextContent("Google");
    expect(summary()).toHaveTextContent("gemini-test");
  });

  it("keeps the transcript folded and opens the paragraph of a time mark", async () => {
    await open();
    expect(screen.queryByTestId("result-text")).toBeNull();
    expect(button("Show the transcript")).toHaveAttribute("aria-expanded", "false");

    fireEvent.click(button("Show in the transcript: 00:12:34"));
    await settle();

    const sheet = screen.getByTestId("result-text");
    const at = within(sheet).getByText("We ship on Friday.");
    expect(at).toHaveClass("result-at");
    expect(at).toHaveFocus();
    expect(button("Hide the transcript")).toHaveAttribute("aria-expanded", "true");

    fireEvent.click(button("Show in the transcript: 00:20:05"));
    await settle();
    expect(within(sheet).getByText("Anna checks the installer.")).toHaveFocus();
    expect(at).not.toHaveClass("result-at");
    // One main action still: the text's own copy is secondary here.
    expect(mains()).toEqual([button("Copy summary")]);
  });

  it("shows a mark as plain time when the transcript has no times", async () => {
    found = { data: DATA, pdf: PDF, markdown: MD, timed: null };
    await open();
    expect(screen.queryByRole("button", { name: /Show in the transcript/ })).toBeNull();
    expect(summary()).toHaveTextContent("00:12:34");
  });

  it("repeats the summary alone, after a warning and the consent", async () => {
    sends = [
      { kind: "summary", host: "generativelanguage.googleapis.com", local: false, parts: ["text"] },
    ];
    await open();
    const again = button("Make the summary again");
    expect(again).toHaveAccessibleDescription(/sends the text to Google.*may cost money/);

    fireEvent.click(again);
    await settle();
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    expect(asked()).not.toContain("run_brief_for_item");

    fireEvent.click(button("Allow and continue"));
    await settle();
    expect(asked()).toContain("run_brief_for_item");
    expect(asked()).not.toContain("transcribe_artifact");
    expect(asked()).not.toContain("acquire_media_item");
  });

  it("says what an incomplete summary lacks, with the text and one repeat button", async () => {
    data = result({ withoutFrames: true, transcriptGaps: true, missingParts: ["markdown"] });
    found = { data: DATA, pdf: PDF, markdown: null, timed: TIMED };
    await open();

    const note = screen.getByTestId("summary-incomplete");
    expect(note).toHaveTextContent("The summary is incomplete");
    expect(note).toHaveTextContent("no video frames");
    expect(note).toHaveTextContent("gaps");
    expect(note).toHaveTextContent("Markdown");
    expect(summary()).toHaveTextContent("Ship on Friday");
    expect(button("Copy summary")).toBeEnabled();
    expect(screen.getAllByRole("button", { name: /again/i })).toHaveLength(1);
    expect(screen.queryByRole("button", { name: "Open Markdown" })).toBeNull();
  });

  it("says why a summary did not work, with one repeat button", async () => {
    found = null;
    stored = [done({ summaryIssue: "summaryFailed", summaryReason: "limit" })];
    await open();

    const note = screen.getByTestId("summary-failed");
    expect(note).toHaveTextContent("The text is ready, but the summary did not work");
    expect(note).toHaveTextContent("asks to wait");
    expect(mains()).toEqual([button("Make the summary again")]);
    expect(screen.queryByRole("button", { name: "Make a summary" })).toBeNull();
    // Without a summary the text is what there is to read.
    expect(screen.getByTestId("result-text")).toHaveTextContent("We ship on Friday.");
  });

  it("says what to do when no service is set up", async () => {
    found = null;
    stored = [done({ summaryIssue: "summaryNotConfigured" })];
    await open({ ...base, geminiApiKey: "" });

    expect(screen.getByText(/no language model is set up/)).toBeInTheDocument();
    fireEvent.click(button("Set up summaries"));
    expect(onFix).toHaveBeenCalledWith("summary");
    expect(mains()).toEqual([button("Set up summaries")]);
  });

  it.each([
    ["ru", "Скопировать итоги", "не указан"],
    ["uk", "Скопіювати підсумки", "не вказано"],
  ])("speaks %s", async (language, copy, nobody) => {
    await i18n.changeLanguage(language);
    await open();
    expect(button(copy)).toBeEnabled();
    expect(within(summary()).getAllByTestId("summary-task")[1]).toHaveTextContent(nobody);
  });
});
