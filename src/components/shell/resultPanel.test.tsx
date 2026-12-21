/** Card 210: the panel of the finished text is one row of actions; the menus hold the rest. */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { row, settings as base } from "../../lib/queueLifecycle/testPorts";
import type { RecordDoc } from "../../lib/record/record";
import type { AppSettings } from "../../types/settings";
import { QueuePanel } from "../QueuePanel";

const settings = { ...base, geminiApiKey: "" };
const PATH = "C:\\Out\\first.txt";

let n = 0;
function record(extra: Partial<RecordDoc> = {}): RecordDoc {
  n += 1;
  return {
    id: `panel-${n}`,
    title: "Spring market planning",
    madeBy: "local",
    hasTimes: true,
    durationMs: 60_000,
    revision: 0,
    canUndo: false,
    canRedo: false,
    speakers: [],
    phrases: [{ id: 1, kind: "speech", startMs: 0, endMs: 1_000, text: "Helo there.", speakerId: null }],
    paragraphs: [{ phraseIds: [1], speakerId: null, startMs: 0, endMs: 1_000 }],
    ...extra,
  };
}

let doc: RecordDoc;
let invoked: Array<{ cmd: string; args: any }> = [];
let persisted: AppSettings[] = [];
const calls = (cmd: string) => invoked.filter((c) => c.cmd === cmd);
const settle = (ms = 30) => act(() => new Promise<void>((r) => setTimeout(r, ms)));

beforeEach(() => {
  doc = record();
  invoked = [];
  persisted = [];
  localStorage.clear();
  Element.prototype.scrollIntoView = () => {};
  Object.defineProperty(navigator, "clipboard", {
    configurable: true,
    value: { writeText: vi.fn(async () => {}) },
  });
  mockWindows("main");
  mockIPC((cmd, args: any) => {
    invoked.push({ cmd, args });
    if (cmd === "load_ui_queue_state") {
      return { items: [row("first", "done", "done", { transcriptPath: PATH })], disk: {} };
    }
    if (cmd === "read_record_text") return "The text of the file.";
    if (cmd === "open_record_for_item") return doc.id;
    if (cmd === "read_record") return structuredClone(doc);
    if (cmd === "record_clipboard_text") return args.stamps ? "[00:00:00] stamped" : "plain";
    if (cmd === "apply_record_op") {
      doc = {
        ...doc,
        revision: doc.revision! + 1,
        phrases: doc.phrases.map((p) => {
          const by = args.op.texts.find((t: any) => t.phraseId === p.id);
          return by ? { ...p, text: by.text } : p;
        }),
      };
      return doc.revision;
    }
    if (cmd === "update_record_text_file") return { status: "written", path: PATH };
    return null;
  });
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

async function open(extra: Partial<AppSettings> = {}) {
  function Held() {
    const [held, setHeld] = useState<AppSettings>({ ...settings, ...extra });
    return (
      <QueuePanel
        settings={held}
        readinessComplete={true}
        onPersistSettings={(next) => {
          persisted.push(next);
          setHeld(next);
        }}
      />
    );
  }
  render(<Held />);
  await settle();
  const feed = screen.getByRole("complementary", { name: "Records" });
  fireEvent.click(within(feed).getByRole("button", { name: /first/ }));
  await settle();
  await settle();
}

const bar = () => screen.getByTestId("result-bar");
const inBar = (name: string) => within(bar()).getByRole("button", { name });

describe("the panel of the finished text (card 210)", () => {
  it("keeps 'Open text file' as a button of its own, in the row, not in a menu", async () => {
    await open();
    const openFile = inBar("Open text file");
    expect(openFile).toBeVisible();
    // Neither the Save as list nor the "⋯" list is open, and the button is there.
    expect(screen.queryByRole("group", { name: "Export the current text" })).toBeNull();
    expect(openFile.closest(".result-menu-list")).toBeNull();

    fireEvent.click(inBar("Save as"));
    const list = screen.getByRole("group", { name: "Export the current text" });
    expect(within(list).queryByRole("button", { name: "Open text file" })).toBeNull();
    expect(inBar("Open text file")).toBeVisible();
  });

  it("has 'Copy' and 'Save as' as menus, with the update of the file inside 'Save as'", async () => {
    await open();
    const copyMore = inBar("Copy options");
    const saveAs = inBar("Save as");
    expect(copyMore).toHaveAttribute("aria-expanded", "false");
    expect(saveAs).toHaveAttribute("aria-expanded", "false");
    // Closed: no loose "Update", "Show in folder" or "Export" buttons in the row.
    expect(within(bar()).queryByRole("button", { name: "Update the text file in the folder" })).toBeNull();
    expect(within(bar()).queryByRole("button", { name: "Show in folder" })).toBeNull();

    fireEvent.click(saveAs);
    const list = screen.getByRole("group", { name: "Export the current text" });
    for (const name of [
      "Text (.txt)",
      "Subtitles (.srt)",
      "Subtitles (.vtt)",
      "Data (.json)",
      "Update the text file in the folder",
      "Show in folder",
    ]) {
      expect(within(list).getByRole("button", { name })).toBeEnabled();
    }
    expect(within(list).getByRole("separator")).toBeInTheDocument();

    fireEvent.click(copyMore);
    // One list at a time is not promised, but each one has its own name.
    expect(screen.getByRole("group", { name: "Copy options" })).toBeInTheDocument();
  });

  it("has no 'with times' box on the panel: 'Copy' menu has one-time 'with' and 'without times'", async () => {
    await open();
    expect(within(bar()).queryByRole("checkbox")).toBeNull();
    expect(screen.queryByText(/Adds the time before each paragraph/)).toBeNull();

    // The main part copies the clean text.
    fireEvent.click(inBar("Copy text"));
    await settle();
    expect(navigator.clipboard.writeText).toHaveBeenLastCalledWith("plain");

    fireEvent.click(inBar("Copy options"));
    // Neither item is a switch: no pressed state, and no setting is written.
    for (const name of ["Copy with times", "Copy without times"]) {
      expect(screen.getByRole("button", { name })).not.toHaveAttribute("aria-pressed");
    }
    fireEvent.click(screen.getByRole("button", { name: "Copy with times" }));
    await settle();
    expect(persisted).toEqual([]);
    expect(screen.queryByRole("group", { name: "Copy options" })).toBeNull();
    expect(inBar("Copy options")).toHaveFocus();
  });

  it("takes the default of the main button from the one setting; the menu items stay one-time", async () => {
    await open({ copyWithTimestamps: true });
    fireEvent.click(inBar("Copy options"));
    expect(screen.getByRole("button", { name: "Copy without times" })).toBeEnabled();
    fireEvent.keyDown(screen.getByRole("button", { name: "Copy with times" }), { key: "Escape" });
    expect(screen.queryByRole("group", { name: "Copy options" })).toBeNull();
    expect(inBar("Copy options")).toHaveFocus();
  });

  it("has 'Find and replace', 'Versions' and '⋯' on the panel", async () => {
    await open();
    expect(inBar("Find and replace")).toBeVisible();
    expect(inBar("Versions")).toBeVisible();
    const more = inBar("More actions");
    expect(more).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(more);
    expect(screen.getByRole("button", { name: "Hide side panel" })).toBeInTheDocument();
    // The one row: the text itself follows it.
    expect(bar().compareDocumentPosition(screen.getByTestId("result-text"))).toBe(
      Node.DOCUMENT_POSITION_FOLLOWING,
    );
  });

  it("does not put an edit into the file until 'Update the text file in the folder' is pressed", async () => {
    await open();
    fireEvent.click(within(screen.getByTestId("result-text")).getByRole("button", { name: "Edit the paragraph at 00:00:00" }));
    await settle();
    const field = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Text of the paragraph" });
    fireEvent.change(field, { target: { value: "Hello there." } });
    fireEvent.keyDown(field, { code: "Enter", key: "Enter", ctrlKey: true });
    await settle();

    // The record has the change; the file in the folder does not.
    expect(calls("apply_record_op")).toHaveLength(1);
    expect(doc.phrases[0].text).toBe("Hello there.");
    expect(calls("update_record_text_file")).toHaveLength(0);
    expect(calls("export_record")).toHaveLength(0);
    expect(screen.getByText(/does not have the changes made here/)).toBeInTheDocument();

    fireEvent.click(inBar("Save as"));
    fireEvent.click(screen.getByRole("button", { name: "Update the text file in the folder" }));
    await settle();

    expect(calls("update_record_text_file")).toHaveLength(1);
    expect(calls("update_record_text_file")[0].args).toMatchObject({ recordId: doc.id, saveAsNew: false });
    // The list closed with the press.
    expect(screen.queryByRole("group", { name: "Export the current text" })).toBeNull();
  });
});
