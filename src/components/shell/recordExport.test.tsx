/** Card 149: export of a record from its screen. */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { useState } from "react";
import type { AppSettings } from "../../types/settings";
import i18n from "i18next";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { row, settings as base } from "../../lib/queueLifecycle/testPorts";
import type { RecordDoc } from "../../lib/record/record";
import type { QueueItem } from "../../types/queue";
import { QueuePanel } from "../QueuePanel";

const settings = { ...base, geminiApiKey: "" };
const PATH = "C:\\Out\\first.txt";

function record(extra: Partial<RecordDoc> = {}): RecordDoc {
  return {
    id: "rec-1",
    title: "Spring market planning",
    madeBy: "local",
    hasTimes: true,
    durationMs: 60_000,
    revision: 0,
    speakers: [],
    phrases: [{ id: 1, kind: "speech", startMs: 0, endMs: 1_000, text: "Hello.", speakerId: null }],
    paragraphs: [{ phraseIds: [1], speakerId: null, startMs: 0, endMs: 1_000 }],
    ...extra,
  };
}

let invoked: Array<{ cmd: string; args: unknown }> = [];
let stored: QueueItem[] = [];
let doc: RecordDoc | null = record();
let saved: () => unknown = () => "C:\\Out\\first (2).srt";
let updated: (args: { saveAsNew: boolean }) => unknown = () => ({ status: "written", path: PATH });

const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 30)));

beforeEach(() => {
  invoked = [];
  stored = [row("first", "done", "done", { transcriptPath: PATH })];
  doc = record();
  saved = () => "C:\\Out\\first (2).srt";
  localStorage.clear();
  Element.prototype.scrollIntoView = () => {};
  Object.defineProperty(navigator, "clipboard", {
    configurable: true,
    value: { writeText: vi.fn(async () => {}) },
  });
  mockWindows("main");
  mockIPC((cmd, args) => {
    invoked.push({ cmd, args });
    if (cmd === "load_ui_queue_state") return { items: stored, disk: {} };
    if (cmd === "read_record_text") return "The text of the file.";
    if (cmd === "open_record_for_item") return doc ? doc.id : null;
    if (cmd === "read_record") return doc;
    if (cmd === "record_clipboard_text") return "plain";
    if (cmd === "export_record") return saved();
    if (cmd === "update_record_text_file") return updated(args as { saveAsNew: boolean });
    return null;
  });
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  await i18n.changeLanguage("en");
});

async function open() {
  // Like the app: what is saved (the box "Copy with times") comes back as the settings.
  function Held() {
    const [held, setHeld] = useState<AppSettings>(settings);
    return <QueuePanel settings={held} readinessComplete={true} onPersistSettings={setHeld} />;
  }
  render(<Held />);
  await settle();
  const feed = document.querySelector("aside")!;
  fireEvent.click(within(feed).getByRole("button", { name: /first/ }));
  await settle();
  await settle();
}

const exportButton = () => screen.getByRole("button", { name: "Save as" });
const choice = (name: string) => screen.getByRole("button", { name });
const exported = () => invoked.filter((c) => c.cmd === "export_record");
const status = () => screen.getByTestId("export-status");

describe("export of a record", () => {
  it("sits beside Copy text and offers four formats, with the update and the folder under a line", async () => {
    await open();

    expect(screen.getByTestId("result-bar")).toContainElement(exportButton());
    expect(exportButton()).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(exportButton());

    expect(exportButton()).toHaveAttribute("aria-expanded", "true");
    for (const name of ["Text (.txt)", "Subtitles (.srt)", "Subtitles (.vtt)", "Data (.json)"]) {
      expect(choice(name)).toBeEnabled();
    }
    // Card 210: "Update the file" and "Show in folder" live in this menu.
    expect(choice("Update the text file in the folder")).toBeEnabled();
    expect(choice("Show in folder")).toBeEnabled();
  });

  it("asks for the chosen format with the stamps setting and says where it was saved", async () => {
    await open();
    fireEvent.click(screen.getByRole("button", { name: "Copy options" }));
    fireEvent.click(screen.getByRole("button", { name: "Copy with times" }));
    fireEvent.click(exportButton());
    fireEvent.click(choice("Subtitles (.srt)"));
    await settle();

    expect(exported()).toEqual([
      {
        cmd: "export_record",
        args: {
          recordId: "rec-1",
          format: "srt",
          stamps: true,
          speakerLabel: "Speaker {n}",
          lostLabel: "[This part was not transcribed: {from}–{to}]",
        },
      },
    ]);
    expect(status()).toHaveTextContent("Saved: C:\\Out\\first (2).srt");
    expect(screen.queryByRole("button", { name: "Subtitles (.srt)" })).toBeNull();
    expect(exportButton()).toHaveFocus();
  });

  it("says nothing when the window was closed", async () => {
    saved = () => null;
    await open();
    fireEvent.click(exportButton());
    fireEvent.click(choice("Data (.json)"));
    await settle();

    expect(status()).toHaveTextContent("");
    expect(exportButton()).toBeEnabled();
  });

  it.each([
    ["export-would-replace-result: taken", "holds a result of the app"],
    ["record-no-timings: none", "This record has no phrase times."],
    ["record-empty-text: none", "Nothing to save: this record has no text left."],
    ["export-failed: disk full", "Could not save the file."],
  ])("says in words why nothing was saved (%s)", async (refusal, words) => {
    saved = () => {
      throw refusal;
    };
    await open();
    fireEvent.click(exportButton());
    fireEvent.click(choice("Text (.txt)"));
    await settle();

    expect(status()).toHaveTextContent(words);
    expect(status()).not.toHaveTextContent(refusal.split(":")[0]);
  });

  it("closes on Escape and returns to its button", async () => {
    await open();
    fireEvent.click(exportButton());
    fireEvent.keyDown(choice("Text (.txt)"), { key: "Escape" });

    expect(screen.queryByRole("button", { name: "Text (.txt)" })).toBeNull();
    expect(exportButton()).toHaveFocus();
    fireEvent.click(exportButton());
    fireEvent.pointerDown(document.body);
    expect(screen.queryByRole("button", { name: "Text (.txt)" })).toBeNull();
  });

  it.each([
    ["en", "Save as", "This record has no phrase times. Make it again to get subtitles."],
    ["ru", "Сохранить как", "У этой записи нет времени фраз. Сделайте её заново, чтобы получить субтитры."],
  ])("turns subtitles off for a record without times and says why (%s)", async (lng, name, why) => {
    doc = record({
      hasTimes: false,
      phrases: [{ id: 1, kind: "speech", startMs: null, endMs: null, text: "Hello.", speakerId: null }],
      paragraphs: [{ phraseIds: [1], speakerId: null, startMs: null, endMs: null }],
    });
    await i18n.changeLanguage(lng);
    await open();
    fireEvent.click(screen.getByRole("button", { name }));

    const srt = screen.getByRole("button", { name: /\(\.srt\)/ });
    const vtt = screen.getByRole("button", { name: /\(\.vtt\)/ });
    expect(srt).toBeDisabled();
    expect(vtt).toBeDisabled();
    expect(srt).toHaveAccessibleDescription(why);
    expect(screen.getByText(why)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /\(\.txt\)/ })).toBeEnabled();
    expect(screen.getByRole("button", { name: /\(\.json\)/ })).toBeEnabled();
  });

  it("is not offered for a text without a record", async () => {
    doc = null;
    await open();
    expect(screen.queryByRole("button", { name: "Save as" })).toBeNull();
  });
});

describe("the text file of a changed record", () => {
  const note =
    "The text file does not have the changes made here. Open “Save as” and press “Update the text file in the folder” to put them there.";

  it("is said to be without the changes, beside the button that opens it", async () => {
    doc = record({ revision: 2 });
    await open();

    expect(screen.getByText(note)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Open text file" })).toHaveAccessibleDescription(note);
  });

  it("gets no note while nothing was changed", async () => {
    await open();
    expect(screen.queryByText(note)).toBeNull();
    expect(screen.getByRole("button", { name: "Open text file" })).not.toHaveAccessibleDescription();
  });
});

describe("update of the text file in the folder (card 160)", () => {
  const update = () => {
    // The update is one item of "Save as": the list is opened first.
    if (!screen.queryByRole("group", { name: "Export the current text" })) {
      fireEvent.click(exportButton());
    }
    return screen.getByRole("button", { name: "Update the text file in the folder" });
  };
  const calls = () => invoked.filter((c) => c.cmd === "update_record_text_file");

  it("asks Rust to write the current text and says which file was updated", async () => {
    await open();
    fireEvent.click(update());
    await settle();

    expect(calls()).toHaveLength(1);
    expect(calls()[0].args).toMatchObject({ recordId: "rec-1", saveAsNew: false });
    expect(status()).toHaveTextContent("The text file in the folder is updated: C:\\Out\\first.txt");
  });

  it("a file changed outside the program is refused, a new name is offered and saved only when asked", async () => {
    updated = ({ saveAsNew }) =>
      saveAsNew
        ? { status: "written", path: "C:\\Out\\first (2).txt" }
        : { status: "changed", path: "C:\\Out\\first (2).txt" };
    await open();
    fireEvent.click(update());
    await settle();

    expect(status()).toHaveTextContent("changed outside the program, so it was not replaced");
    expect(status()).toHaveTextContent("“first (2).txt”");
    expect(calls()).toHaveLength(1);

    fireEvent.click(screen.getByRole("button", { name: "Save as “first (2).txt”" }));
    await settle();

    expect(calls()).toHaveLength(2);
    expect(calls()[1].args).toMatchObject({ saveAsNew: true });
    expect(status()).toHaveTextContent("The text file in the folder is updated: C:\\Out\\first (2).txt");
  });

  it("says when the record has no text file", async () => {
    updated = () => {
      throw "update-no-file: none";
    };
    await open();
    fireEvent.click(update());
    await settle();

    expect(status()).toHaveTextContent("has no text file in the folder");
  });
});
