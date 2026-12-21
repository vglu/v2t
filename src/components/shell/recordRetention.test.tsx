/**
 * Card 165: what a record keeps on disk and how it goes. The real <QueuePanel/>
 * with the real record screen; only the Tauri transport is replaced.
 *
 * The queue buttons never delete a record (design §5, I7): "Delete record…" on the
 * record's screen is the one way (card 211: one button, a box for the stored record), and
 * it never touches the result folder.
 */
import { clearMocks, mockConvertFileSrc, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import i18n from "i18next";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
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
    durationMs: 120_000,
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
let fail: Record<string, string> = {};
let exported: string | null | Promise<string> = "C:\\Elsewhere\\first.txt";
let media: (soundOnly: boolean) => unknown = () => null;

const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 30)));
const called = (cmd: string) => invoked.filter((c) => c.cmd === cmd);
const DELETING = /^(delete_record|delete_all_record_audio|delete_unlisted_records)$/;

beforeEach(() => {
  invoked = [];
  stored = [row("first", "done", "done", { transcriptPath: PATH })];
  doc = record();
  fail = {};
  exported = "C:\\Elsewhere\\first.txt";
  media = () => null;
  localStorage.clear();
  Element.prototype.scrollIntoView = () => {};
  mockWindows("main");
  mockConvertFileSrc("windows");
  mockIPC((cmd, args) => {
    invoked.push({ cmd, args });
    if (fail[cmd]) throw fail[cmd];
    if (cmd === "load_ui_queue_state") return { items: stored, disk: {} };
    if (cmd === "read_record_text") return "The text of the file.";
    if (cmd === "open_record_for_item") return doc ? doc.id : null;
    if (cmd === "read_record") return doc;
    if (cmd === "record_clipboard_text") return "plain";
    if (cmd === "export_record") return exported;
    if (cmd === "open_record_media") return media((args as { soundOnly: boolean }).soundOnly);
    if (cmd === "make_playback_copy") return { soundOnly: true, savedBytes: 2048 };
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

async function open() {
  render(<QueuePanel settings={settings} readinessComplete={true} />);
  await settle();
  const feed = screen.getByRole("complementary");
  fireEvent.click(within(feed).getByRole("button", { name: /first/ }));
  await settle();
  await settle();
}

const dialog = () => screen.getByRole("dialog");
const feedRows = () => screen.queryAllByTestId("queue-row");
const sheet = () => screen.getByTestId("result-text");
const askToDelete = () => screen.getByRole("button", { name: "Delete record…" });

const EXACT = "The record leaves the list. The files in the result folder stay.";
const ALSO = "Also delete the saved audio and my edits";

describe("the queue buttons do not delete records", () => {
  it("'Clear finished' calls no deleting command and the record stays", async () => {
    render(<QueuePanel settings={settings} readinessComplete={true} />);
    await settle();
    expect(feedRows()).toHaveLength(1);

    fireEvent.click(screen.getByRole("button", { name: "Actions with the list" }));
    fireEvent.click(screen.getByRole("button", { name: "Clear finished" }));
    await settle();

    expect(feedRows()).toHaveLength(0);
    expect(invoked.filter((c) => DELETING.test(c.cmd) || c.cmd === "delete_record_audio")).toEqual([]);
  });

  it("'Clear the whole list' and its yes call no deleting command either", async () => {
    render(<QueuePanel settings={settings} readinessComplete={true} />);
    await settle();

    fireEvent.click(screen.getByRole("button", { name: "Actions with the list" }));
    fireEvent.click(screen.getByRole("button", { name: "Clear the whole list…" }));
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Clear the list" }));
    await settle();

    expect(feedRows()).toHaveLength(0);
    expect(invoked.filter((c) => DELETING.test(c.cmd) || c.cmd === "delete_record_audio")).toEqual([]);
  });

  it("'Delete record…' without the box deletes no stored record", async () => {
    await open();
    fireEvent.click(askToDelete());
    fireEvent.click(within(dialog()).getByRole("button", { name: "Delete" }));
    await settle();
    expect(invoked.filter((c) => DELETING.test(c.cmd) || c.cmd === "delete_record_audio")).toEqual([]);
  });
});

describe("Delete record on the record's screen", () => {
  it("asks in the exact words and offers to export the text first", async () => {
    await open();
    fireEvent.click(askToDelete());

    expect(within(dialog()).getByText(EXACT)).toBeInTheDocument();
    expect(within(dialog()).getByRole("button", { name: "Export text first" })).toBeEnabled();
    expect(within(dialog()).getByRole("button", { name: "Cancel" })).toBeEnabled();
    expect(called("delete_record")).toEqual([]);
  });

  it("says it in Russian too", async () => {
    await act(async () => {
      await i18n.changeLanguage("ru");
    });
    await open();
    fireEvent.click(screen.getByRole("button", { name: "Удалить запись…" }));

    expect(
      within(dialog()).getByText("Запись пропадёт из списка. Файлы в папке результата останутся."),
    ).toBeInTheDocument();
    expect(
      within(dialog()).getByRole("checkbox", { name: "Удалить и сохранённый звук с моими правками" }),
    ).toBeInTheDocument();
    expect(within(dialog()).getByRole("button", { name: "Сначала выгрузить текст" })).toBeEnabled();
  });

  it("with the box deletes the stored record and the row; the files of the folder stay", async () => {
    await open();
    expect(sheet()).toHaveTextContent("Phrase number 2.");
    fireEvent.click(askToDelete());
    fireEvent.click(within(dialog()).getByRole("checkbox", { name: ALSO }));
    fireEvent.click(within(dialog()).getByRole("button", { name: "Delete" }));
    await settle();

    expect(called("delete_record")).toEqual([{ cmd: "delete_record", args: { recordId: "rec-1" } }]);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(feedRows()).toHaveLength(0);
    // Nothing else was deleted, and no export wrote anything.
    expect(invoked.filter((c) => /^(delete_|update_record_text_file|export_record)/.test(c.cmd)).map((c) => c.cmd)).toEqual([
      "delete_record",
    ]);
  });

  it("cancel and Escape delete nothing", async () => {
    await open();
    fireEvent.click(askToDelete());
    fireEvent.click(within(dialog()).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).toBeNull();

    fireEvent.click(askToDelete());
    fireEvent.keyDown(dialog(), { key: "Escape" });
    await settle();

    expect(screen.queryByRole("dialog")).toBeNull();
    expect(called("delete_record")).toEqual([]);
    expect(sheet()).toHaveTextContent("Phrase number 2.");
  });

  it("'Export text first' saves the text as TXT and the question stays", async () => {
    await open();
    fireEvent.click(askToDelete());
    fireEvent.click(within(dialog()).getByRole("button", { name: "Export text first" }));
    await settle();

    expect(called("export_record")).toHaveLength(1);
    expect(called("export_record")[0].args).toMatchObject({ recordId: "rec-1", format: "txt" });
    expect(within(dialog()).getByRole("status")).toHaveTextContent("Saved");
    expect(within(dialog()).getByRole("button", { name: "Delete" })).toBeEnabled();
    expect(called("delete_record")).toEqual([]);
  });

  it("holds Delete while the text is still being exported", async () => {
    let release: (path: string) => void = () => {};
    exported = new Promise<string>((resolve) => {
      release = resolve;
    });
    await open();
    fireEvent.click(askToDelete());
    fireEvent.click(within(dialog()).getByRole("button", { name: "Export text first" }));
    await settle();

    // The save is still open: Delete must not run and lose the export.
    const del = within(dialog()).getByRole("button", { name: "Delete" });
    expect(del).toBeDisabled();
    fireEvent.click(del);
    expect(called("delete_record")).toEqual([]);

    await act(async () => {
      release("C:\\Elsewhere\\first.txt");
      await settle();
    });
    expect(within(dialog()).getByRole("button", { name: "Delete" })).toBeEnabled();
  });

  it("a closed save window says nothing was saved and keeps the question", async () => {
    exported = null;
    await open();
    fireEvent.click(askToDelete());
    fireEvent.click(within(dialog()).getByRole("button", { name: "Export text first" }));
    await settle();

    expect(within(dialog()).getByRole("status")).toHaveTextContent("Nothing was saved");
    expect(called("delete_record")).toEqual([]);
  });

  it("a refusal to delete says so and leaves the record", async () => {
    fail.delete_record = "delete record files: in use";
    await open();
    fireEvent.click(askToDelete());
    fireEvent.click(within(dialog()).getByRole("checkbox", { name: ALSO }));
    fireEvent.click(within(dialog()).getByRole("button", { name: "Delete" }));
    await settle();

    expect(within(dialog()).getByRole("alert")).toHaveTextContent("The record could not be deleted. Try again.");
    expect(within(dialog()).getByRole("button", { name: "Delete" })).toBeEnabled();
    expect(sheet()).toHaveTextContent("Phrase number 2.");
  });

  it("is offered for a text that has no stored record too, without the box", async () => {
    doc = null;
    await open();
    expect(sheet()).toHaveTextContent("The text of the file.");
    fireEvent.click(askToDelete());
    expect(within(dialog()).queryByRole("checkbox")).toBeNull();
    expect(within(dialog()).queryByRole("button", { name: "Export text first" })).toBeNull();
  });
});

describe("downloading the sound again (card 150)", () => {
  const again = () => screen.getByRole("button", { name: "Download audio" });

  it("is offered for a record from a link that kept no audio, and fills the line", async () => {
    doc = record({ sourceKind: "link" });
    await open();
    expect(screen.getByTestId("record-audio-missing")).toHaveTextContent("No saved audio");

    doc = record({ sourceKind: "link", audioBytes: 14 * 1024 * 1024, hasAudioCopy: true });
    fireEvent.click(again());
    await settle();

    expect(called("save_record_audio_again")).toEqual([
      { cmd: "save_record_audio_again", args: { recordId: "rec-1" } },
    ]);
    expect(screen.getByTestId("record-audio")).toHaveTextContent("Audio saved · 14 MB");
    expect(screen.queryByTestId("record-audio-missing")).toBeNull();
  });

  it("says that it did not come and keeps the button", async () => {
    doc = record({ sourceKind: "link" });
    fail.save_record_audio_again = "record-audio-failed: This record has no saved audio: HTTP 403";
    await open();
    fireEvent.click(again());
    await settle();

    expect(screen.getByTestId("record-audio-missing")).toHaveTextContent(
      "The audio could not be downloaded.",
    );
    expect(again()).toBeEnabled();
  });

  it("is not offered for a record of a file, nor for one that keeps its audio", async () => {
    doc = record({ sourceKind: "local" });
    await open();
    expect(screen.queryByRole("button", { name: "Download audio" })).toBeNull();
    cleanup();

    doc = record({ sourceKind: "link", audioBytes: 1024, hasAudioCopy: true });
    await open();
    expect(screen.queryByRole("button", { name: "Download audio" })).toBeNull();
  });
});

describe("an old picture format (card 152)", () => {
  it("says why only the sound plays when the picture could not be made playable", async () => {
    media = (soundOnly) =>
      soundOnly
        ? { path: "C:\\Data\\records\\rec-1\\playback.m4a", kind: "audio", from: "playback" }
        : { path: "C:\\Videos\\old.avi", kind: "video", from: "original", wantsCopy: true };
    await open();
    await settle();

    await settle();
    await settle();
    expect(invoked.map((c) => c.cmd)).toContain("make_playback_copy");
    expect(screen.getByTestId("player-sound-only")).toHaveTextContent(
      "The picture of this file cannot be shown here, so only the sound plays.",
    );
  });

  it("says nothing for a file that plays as it is", async () => {
    media = () => ({ path: "C:\\Videos\\ok.mp4", kind: "video", from: "original" });
    await open();
    expect(screen.queryByTestId("player-sound-only")).toBeNull();
  });
});
