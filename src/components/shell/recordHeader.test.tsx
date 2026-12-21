/**
 * Card 211: the head of a record is one line, what the record keeps is one line at the
 * foot, there is one "Delete record…", the notes are out of the way of the text, and
 * "Copy with times" is a one-time action. The real <QueuePanel/>; only the transport is replaced.
 */
import { clearMocks, mockConvertFileSrc, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import i18n from "i18next";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { row, settings as base } from "../../lib/queueLifecycle/testPorts";
import type { RecordDoc } from "../../lib/record/record";
import type { QueueItem } from "../../types/queue";
import type { AppSettings } from "../../types/settings";
import { QueuePanel } from "../QueuePanel";

const settings: AppSettings = { ...base, geminiApiKey: "" };
const PATH = "C:\\Out\\first.txt";

function record(extra: Partial<RecordDoc> = {}): RecordDoc {
  return {
    id: "rec-1",
    title: "Spring market planning",
    madeBy: "local",
    hasTimes: true,
    durationMs: 24 * 60_000,
    speakers: [],
    phrases: [1, 2].map((id) => ({
      id,
      kind: "speech" as const,
      startMs: id * 1000,
      endMs: id * 1000 + 500,
      text: `Phrase number ${id}.`,
      speakerId: null,
    })),
    paragraphs: [{ phraseIds: [1, 2], speakerId: null, startMs: 1000, endMs: 2500 }],
    ...extra,
  };
}

let invoked: Array<{ cmd: string; args: unknown }> = [];
let stored: QueueItem[] = [];
let doc: RecordDoc | null = record();
let writeText = vi.fn(async (_text: string) => {});
let persisted: AppSettings[] = [];

const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 30)));
const called = (cmd: string) => invoked.filter((c) => c.cmd === cmd);

beforeEach(() => {
  invoked = [];
  persisted = [];
  stored = [row("first", "done", "done", { transcriptPath: PATH, language: "ru", createdAt: Date.UTC(2026, 11, 1) })];
  doc = record();
  writeText = vi.fn(async (_text: string) => {});
  localStorage.clear();
  Element.prototype.scrollIntoView = () => {};
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
  mockWindows("main");
  mockConvertFileSrc("windows");
  mockIPC((cmd, args) => {
    invoked.push({ cmd, args });
    if (cmd === "load_ui_queue_state") return { items: stored, disk: {} };
    if (cmd === "read_record_text") return "The text of the file.";
    if (cmd === "open_record_for_item") return doc ? doc.id : null;
    if (cmd === "read_record") return doc;
    if (cmd === "record_clipboard_text") {
      return (args as { stamps: boolean }).stamps ? "[00:00:00] stamped" : "plain";
    }
    return null;
  });
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  await act(async () => {
    await i18n.changeLanguage("en");
  });
});

async function open(shown: AppSettings = settings) {
  render(
    <QueuePanel
      settings={shown}
      readinessComplete={true}
      onPersistSettings={(next) => {
        persisted.push(next);
      }}
    />,
  );
  await settle();
  const feed = screen.getByRole("complementary", { name: "Records" });
  fireEvent.click(within(feed).getByRole("button", { name: /first/ }));
  await settle();
  await settle();
}

const sheet = () => screen.getByTestId("result-text");
const dialog = () => screen.getByRole("dialog");
const feedRows = () => screen.queryAllByTestId("queue-row");
const before = (a: Element, b: Element) =>
  Boolean(a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING);

describe("the head of a record is one line", () => {
  it("holds the title and a short 'done · Russian · 24 min', and no line of source or date", async () => {
    await open();
    const head = document.querySelector("header.record-head")!;
    const shown = [...head.querySelectorAll(":scope > *")].filter((el) => !el.matches(".sr-only"));
    expect(shown).toHaveLength(2);
    expect(shown[0]).toBe(screen.getByTestId("record-title"));
    expect(shown[1]).toBe(screen.getByTestId("record-meta"));
    expect(screen.getByTestId("record-meta")).toHaveTextContent("done · Russian · 24 min");
    // The link or file and the date are in the tooltip, and still read by a screen reader.
    expect(screen.getByTestId("record-meta")).toHaveAttribute("title", expect.stringMatching(/added/));
    expect(screen.getByTestId("record-source")).toHaveClass("sr-only");
  });

  it("leaves out what is not known (no language, no length)", async () => {
    stored = [row("first", "done", "done", { transcriptPath: PATH })];
    doc = record({ durationMs: undefined });
    await open();
    expect(screen.getByTestId("record-meta")).toHaveTextContent(/^done$/);
  });
});

describe("what the record keeps is one line at the foot", () => {
  it("says where it is saved and the size of the sound, under the text", async () => {
    doc = record({ audioBytes: 6 * 1024 * 1024, hasAudioCopy: true });
    await open();
    const foot = screen.getByTestId("result-storage");
    expect(before(sheet(), foot)).toBe(true);
    expect(foot).toHaveTextContent("Saved: C:\\Out\\first.txt");
    expect(within(foot).getByTestId("record-audio")).toHaveTextContent("Audio saved · 6 MB");
    expect(within(foot).getByRole("button", { name: "Delete audio" })).toBeEnabled();
    // Nothing of it is above the text.
    expect(before(screen.getByTestId("record-audio"), sheet())).toBe(false);
  });
});

describe("one 'Delete record…'", () => {
  const ask = () => screen.getByRole("button", { name: "Delete record…" });

  it("is the only way to delete: no 'Remove from list' beside it", async () => {
    await open();
    expect(screen.getAllByRole("button", { name: /Delete record|Remove from list/ })).toHaveLength(1);
    expect(screen.queryByRole("button", { name: "Remove from list" })).toBeNull();
  });

  it("asks with a box 'Also delete the saved audio and my edits', off at first", async () => {
    await open();
    fireEvent.click(ask());
    expect(within(dialog()).getByRole("checkbox", { name: "Also delete the saved audio and my edits" })).not.toBeChecked();
    expect(within(dialog()).getByRole("button", { name: "Export text first" })).toBeEnabled();
    expect(called("delete_record")).toEqual([]);
  });

  it("without the box the record leaves the list and its stored data stays", async () => {
    await open();
    fireEvent.click(ask());
    fireEvent.click(within(dialog()).getByRole("button", { name: "Delete" }));
    await settle();
    expect(called("delete_record")).toEqual([]);
    expect(feedRows()).toHaveLength(0);
  });

  it("with the box it deletes the stored record as well, then the row", async () => {
    await open();
    fireEvent.click(ask());
    fireEvent.click(within(dialog()).getByRole("checkbox"));
    fireEvent.click(within(dialog()).getByRole("button", { name: "Delete" }));
    await settle();
    expect(called("delete_record")).toEqual([{ cmd: "delete_record", args: { recordId: "rec-1" } }]);
    expect(feedRows()).toHaveLength(0);
  });

  it("Cancel and Escape delete nothing", async () => {
    await open();
    fireEvent.click(ask());
    fireEvent.click(within(dialog()).getByRole("button", { name: "Cancel" }));
    fireEvent.click(ask());
    fireEvent.keyDown(dialog(), { key: "Escape" });
    await settle();
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(feedRows()).toHaveLength(1);
  });

  it("is there for a record without a stored record too, with no box", async () => {
    doc = null;
    await open();
    fireEvent.click(ask());
    expect(within(dialog()).queryByRole("checkbox")).toBeNull();
    fireEvent.click(within(dialog()).getByRole("button", { name: "Delete" }));
    await settle();
    expect(feedRows()).toHaveLength(0);
  });
});

describe("notes are out of the way of the text", () => {
  it("puts the local origin and the language hint under the text", async () => {
    stored = [row("first", "done", "done", { transcriptPath: PATH, language: "ru", madeBy: "local" })];
    await open();
    expect(before(sheet(), screen.getByTestId("text-origin"))).toBe(true);
    expect(before(sheet(), screen.getByTestId("result-storage"))).toBe(true);
  });

  it("keeps the line about sending the sound online above the text", async () => {
    stored = [row("first", "done", "done", { transcriptPath: PATH, madeBy: "cloud" })];
    await open();
    expect(before(screen.getByTestId("text-origin"), sheet())).toBe(true);
  });

  it("has no note of the stored audio or the file above the text", async () => {
    doc = record({ audioBytes: 1024, hasAudioCopy: true, revision: 2 });
    await open();
    for (const id of ["record-audio", "result-file-note"]) {
      const note = id === "result-file-note" ? document.getElementById(id)! : screen.getByTestId(id);
      expect(before(note, sheet())).toBe(false);
    }
  });
});

describe("'Copy with times' is a one-time action", () => {
  const menu = () => {
    fireEvent.click(screen.getByRole("button", { name: "Copy options" }));
    return screen.getByRole("group", { name: "Copy options" });
  };

  it("the main button copies the clean text", async () => {
    await open();
    fireEvent.click(screen.getByRole("button", { name: "Copy text" }));
    await settle();
    expect(writeText).toHaveBeenLastCalledWith("plain");
  });

  it("offers 'with times' and 'without times', each for one copy, and saves no setting", async () => {
    await open();
    fireEvent.click(within(menu()).getByRole("button", { name: "Copy with times" }));
    await settle();
    expect(writeText).toHaveBeenLastCalledWith("[00:00:00] stamped");
    expect(persisted).toEqual([]);

    // The main button is the same as before.
    fireEvent.click(screen.getByRole("button", { name: /Copy text|Copied/ }));
    await settle();
    expect(writeText).toHaveBeenLastCalledWith("plain");

    fireEvent.click(within(menu()).getByRole("button", { name: "Copy without times" }));
    await settle();
    expect(writeText).toHaveBeenLastCalledWith("plain");
    expect(persisted).toEqual([]);
    expect(within(menu()).queryByRole("button", { pressed: true })).toBeNull();
  });

  it("'without times' stays one-time when the setting asks for times", async () => {
    await open({ ...settings, copyWithTimestamps: true });
    fireEvent.click(within(menu()).getByRole("button", { name: "Copy without times" }));
    await settle();
    expect(writeText).toHaveBeenLastCalledWith("plain");
    expect(persisted).toEqual([]);
  });
});
