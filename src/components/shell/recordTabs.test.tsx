/** Card 212: the tabs "Summary | Text" of an open record. */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import i18n from "../../i18n";
import { forgetTabs } from "../../lib/recordTabs";
import { row, settings as base } from "../../lib/queueLifecycle/testPorts";
import type { QueueItem } from "../../types/queue";
import { QueuePanel } from "../QueuePanel";

const PATH = "C:\\Out\\talk.txt";
const DATA = "C:\\Out\\talk.brief.json";
const TEXT = "Hello everyone.\n\nWe ship on Friday.\n";
const withService = { ...base, briefProvider: "gemini" as const, geminiApiKey: "made-up" };
const noService = { ...base, briefProvider: "none" as const, geminiApiKey: "" };

const result = {
  version: 1,
  kind: "brief",
  title: "Release call",
  date: "2026-12-05",
  summary: "The team agreed on the release.",
  purpose: "",
  decisions: [{ text: "Ship on Friday", time: "00:12:34" }],
  tasks: [],
  openQuestions: [],
  madeBy: { provider: "gemini", model: "m", host: "generativelanguage.googleapis.com" },
  incomplete: { withoutFrames: false, transcriptGaps: false, note: null, missingParts: [] },
};

const TIMED = [
  "WEBVTT",
  "",
  "00:00:01.000 --> 00:00:04.000",
  "Hello everyone.",
  "",
  "00:12:30.000 --> 00:12:40.000",
  "We ship on Friday.",
  "",
].join("\n");

let stored: QueueItem[] = [];
let found: unknown = null;
const done = (extra: Partial<QueueItem> = {}) =>
  row("talk", "done", "done", { transcriptPath: PATH, scenario: "text", ...extra });
const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 30)));

beforeEach(() => {
  forgetTabs();
  stored = [done()];
  found = null;
  mockWindows("main");
  mockIPC((cmd) => {
    if (cmd === "load_ui_queue_state") return { items: stored, disk: {} };
    if (cmd === "read_record_text") return TEXT;
    if (cmd === "find_brief_result") return found;
    if (cmd === "read_brief_result") return result;
    if (cmd === "brief_result_clipboard") return "clip";
    if (cmd === "pending_sends") return [];
    return null;
  });
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  await i18n.changeLanguage("en");
});

async function open(settings: typeof base = withService) {
  render(<QueuePanel settings={settings} readinessComplete={true} onFix={() => {}} />);
  await settle();
  const feed = screen.getByRole("complementary", { name: /Records|Записи/ });
  fireEvent.click(within(feed).getByRole("button", { name: /talk/ }));
  await settle();
}

const tab = (name: string) => screen.getByRole("tab", { name });

describe("the tabs of a record", () => {
  it("has both tabs with a service, switches, and keeps the choice for the session", async () => {
    await open();
    expect(screen.getAllByRole("tab")).toHaveLength(2);
    expect(tab("Text")).toHaveAttribute("aria-selected", "true");
    expect(screen.getByTestId("result-text")).toBeInTheDocument();

    fireEvent.click(tab("Summary"));
    await settle();
    expect(tab("Summary")).toHaveAttribute("aria-selected", "true");
    expect(tab("Text")).toHaveAttribute("aria-selected", "false");

    // Away from the record and back: the same tab, from memory.
    cleanup();
    await open();
    expect(tab("Summary")).toHaveAttribute("aria-selected", "true");
  });

  it("switches with the arrow keys", async () => {
    await open();
    tab("Text").focus();
    fireEvent.keyDown(tab("Text"), { key: "ArrowLeft" });
    await settle();
    expect(tab("Summary")).toHaveAttribute("aria-selected", "true");
    expect(tab("Summary")).toHaveFocus();
  });

  it("opens the summary of a record made in the summary mode", async () => {
    stored = [done({ scenario: "summary" })];
    found = { data: DATA, pdf: null, markdown: null, timed: null };
    await open();
    expect(tab("Summary")).toHaveAttribute("aria-selected", "true");
    expect(screen.getByTestId("summary-result")).toBeInTheDocument();

    fireEvent.click(tab("Text"));
    await settle();
    expect(screen.getByTestId("result-text")).toHaveTextContent("We ship on Friday.");
  });

  it("has no summary tab without a summary and without a service", async () => {
    await open(noService);
    expect(screen.queryByRole("tab")).toBeNull();
    expect(screen.getByTestId("result-text")).toBeInTheDocument();
  });

  it("keeps the summary tab of a record that has a summary, though the service is gone", async () => {
    found = { data: DATA, pdf: null, markdown: null, timed: null };
    await open(noService);
    expect(screen.getAllByRole("tab")).toHaveLength(2);
  });

  it("leads a record without a summary to making one, not to an empty error", async () => {
    await open();
    fireEvent.click(tab("Summary"));
    await settle();
    expect(screen.getByRole("button", { name: "Make a summary" })).toBeEnabled();
    expect(screen.queryByRole("alert")).toBeNull();
    // The text is not repeated under the button: it has its own tab.
    expect(screen.queryByTestId("result-text")).toBeNull();
  });

  it("leads a time mark of the summary to the Text tab and the place in it", async () => {
    found = { data: DATA, pdf: null, markdown: null, timed: TIMED };
    await open();
    fireEvent.click(tab("Summary"));
    await settle();
    fireEvent.click(screen.getByRole("button", { name: "Show in the text: 00:12:34" }));
    await settle();
    expect(tab("Text")).toHaveAttribute("aria-selected", "true");
    const at = within(screen.getByTestId("result-text")).getByText("We ship on Friday.");
    expect(at).toHaveClass("result-at");
    expect(at).toHaveFocus();
  });
});
