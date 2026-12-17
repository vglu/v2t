/** Card 157: name a speaker, merge two, change or split the speaker of paragraphs. */
import { clearMocks, mockConvertFileSrc, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { row, settings as base } from "../../lib/queueLifecycle/testPorts";
import type { RecordDoc } from "../../lib/record/record";
import { QueuePanel } from "../QueuePanel";

const settings = { ...base, geminiApiKey: "" };
const PATH = "C:\\Out\\first.txt";

let number = 0;
/** One phrase to a paragraph, 10 s apart; `who` is the speaker of each. */
function record(...who: number[]): RecordDoc {
  number += 1;
  return {
    id: `spk-${number}`,
    title: "Spring market planning",
    madeBy: "local",
    hasTimes: true,
    durationMs: 120_000,
    revision: 0,
    canUndo: false,
    canRedo: false,
    speakers: [
      { id: 1, name: null, ordinal: 1 },
      { id: 2, name: null, ordinal: 2 },
    ],
    phrases: who.map((speakerId, i) => ({
      id: i + 1,
      kind: "speech",
      startMs: i * 10_000,
      endMs: i * 10_000 + 3_000,
      text: `Phrase ${i + 1}.`,
      speakerId,
    })),
    paragraphs: who.map((speakerId, i) => ({
      phraseIds: [i + 1],
      speakerId,
      startMs: i * 10_000,
      endMs: i * 10_000 + 3_000,
    })),
  };
}

let doc: RecordDoc;
let invoked: Array<{ cmd: string; args: any }> = [];
const calls = (cmd: string) => invoked.filter((call) => call.cmd === cmd).map((call) => call.args);
const ops = () => calls("apply_record_op").map((args) => args.op);
const settle = (ms = 30) => act(() => new Promise<void>((r) => setTimeout(r, ms)));
const proto = window.HTMLMediaElement.prototype;
const original = { play: proto.play, pause: proto.pause, load: proto.load };
const playing = new WeakSet<HTMLMediaElement>();

beforeEach(() => {
  doc = record(1, 1, 2, 2, 2, 1);
  invoked = [];
  localStorage.clear();
  Element.prototype.scrollIntoView = () => {};
  proto.play = function (this: HTMLMediaElement) {
    playing.add(this);
    this.dispatchEvent(new Event("play"));
    return Promise.resolve();
  };
  proto.pause = function (this: HTMLMediaElement) {
    playing.delete(this);
    this.dispatchEvent(new Event("pause"));
  };
  proto.load = () => {};
  Object.defineProperty(proto, "paused", {
    configurable: true,
    get(this: HTMLMediaElement) {
      return !playing.has(this);
    },
  });
  mockWindows("main");
  mockConvertFileSrc("windows");
  mockIPC(
    (cmd, args: any) => {
      invoked.push({ cmd, args });
      if (cmd === "load_ui_queue_state") {
        return { items: [row("first", "done", "done", { transcriptPath: PATH })], disk: {} };
      }
      if (cmd === "read_record_text") return "The text of the file.";
      if (cmd === "open_record_for_item") return doc.id;
      if (cmd === "read_record") return structuredClone(doc);
      if (cmd === "record_clipboard_text") return doc.phrases.map((p) => p.text).join(" ");
      if (cmd === "open_record_media") {
        return { path: "C:\\data\\audio.m4a", kind: "audio", from: "copy" };
      }
      if (cmd === "apply_record_op") {
        if (args.baseRevision !== doc.revision) throw "record-revision-conflict: changed";
        doc = { ...doc, revision: doc.revision! + 1, canUndo: true };
        return doc.revision;
      }
      return null;
    },
    { shouldMockEvents: true },
  );
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 30));
  clearMocks();
  proto.play = original.play;
  proto.pause = original.pause;
  proto.load = original.load;
});

async function open() {
  render(<QueuePanel settings={settings} readinessComplete={true} />);
  await settle();
  const feed = screen.getByRole("complementary", { name: "Records" });
  fireEvent.click(within(feed).getByRole("button", { name: /first/ }));
  await settle();
}

const text = () => screen.getByTestId("result-text");
const paragraph = (start: string) =>
  within(text()).getByRole("button", { name: `Play from ${start}` }).closest<HTMLElement>(".rt-para")!;
const who = () => screen.getByRole("complementary", { name: "Who spoke when" });
const changeButton = (start: string) =>
  within(paragraph(start)).getByRole("button", { name: `Change speaker of the paragraph at ${start}` });
const menu = () => screen.getByRole("group", { name: "Change speaker" });

describe("changing the speaker of paragraphs", () => {
  it("gives only this paragraph, or all from here to the next change of speaker", async () => {
    await open();
    fireEvent.click(changeButton("00:00:00"));
    expect(within(menu()).getByRole("radio", { name: "Only this paragraph" })).toBeChecked();
    fireEvent.click(within(menu()).getByRole("radio", { name: "From here to the next change" }));
    fireEvent.click(within(menu()).getByRole("button", { name: "Speaker 2" }));
    await settle();
    expect(ops()).toEqual([
      { kind: "assignSpeaker", phrases: [1, 2], to: { kind: "existing", speakerId: 2 } },
    ]);
    // The menu is closed after the change.
    expect(screen.queryByRole("group", { name: "Change speaker" })).toBeNull();

    fireEvent.click(changeButton("00:00:20"));
    fireEvent.click(within(menu()).getByRole("button", { name: "Speaker 1" }));
    await settle();
    expect(ops()[1]).toEqual({
      kind: "assignSpeaker",
      phrases: [3],
      to: { kind: "existing", speakerId: 1 },
    });
  });

  it("moves the paragraph, or the run, to a new speaker", async () => {
    await open();
    fireEvent.click(changeButton("00:00:20"));
    fireEvent.click(within(menu()).getByRole("radio", { name: "From here to the next change" }));
    fireEvent.click(within(menu()).getByRole("button", { name: "Move to a new speaker" }));
    await settle();
    expect(ops()).toEqual([{ kind: "assignSpeaker", phrases: [3, 4, 5], to: { kind: "new" } }]);
  });

  it("gives the selected paragraphs, picked with Ctrl and Shift, with the keys 1 to 9", async () => {
    await open();
    fireEvent.click(paragraph("00:00:10"), { ctrlKey: true });
    fireEvent.click(paragraph("00:00:30"), { shiftKey: true });
    expect(paragraph("00:00:10")).toHaveAttribute("data-selected");
    expect(paragraph("00:00:20")).toHaveAttribute("data-selected");
    expect(paragraph("00:00:30")).toHaveAttribute("data-selected");
    expect(paragraph("00:00:00")).not.toHaveAttribute("data-selected");
    // Picking is no listening.
    expect(playing.has(screen.getByTestId("record-media") as HTMLAudioElement)).toBe(false);

    fireEvent.keyDown(paragraph("00:00:20"), { key: "2" });
    await settle();
    expect(ops()).toEqual([
      { kind: "assignSpeaker", phrases: [2, 3, 4], to: { kind: "existing", speakerId: 2 } },
    ]);
    expect(paragraph("00:00:10")).not.toHaveAttribute("data-selected");
  });

  it("gives the focused paragraph to the speaker of that number, and ignores a number nobody has", async () => {
    await open();
    fireEvent.keyDown(paragraph("00:00:50"), { key: "2" });
    await settle();
    expect(ops()).toEqual([
      { kind: "assignSpeaker", phrases: [6], to: { kind: "existing", speakerId: 2 } },
    ]);
    fireEvent.keyDown(paragraph("00:00:50"), { key: "7" });
    fireEvent.keyDown(paragraph("00:00:50"), { key: "2", ctrlKey: true });
    await settle();
    expect(ops()).toHaveLength(1);
  });
});

describe("the speakers of a record", () => {
  it("renames in place: Enter keeps, Escape leaves, an empty name gives the number back", async () => {
    await open();
    fireEvent.click(within(who()).getByRole("button", { name: "Rename Speaker 2" }));
    const field = within(who()).getByRole("textbox", { name: "Name of Speaker 2" });
    fireEvent.change(field, { target: { value: "  Oleg " } });
    fireEvent.keyDown(field, { key: "Enter" });
    await settle();
    expect(ops()).toEqual([{ kind: "renameSpeaker", speakerId: 2, name: "Oleg" }]);
    expect(within(who()).queryByRole("textbox")).toBeNull();

    fireEvent.click(within(who()).getByRole("button", { name: "Rename Speaker 1" }));
    fireEvent.change(within(who()).getByRole("textbox"), { target: { value: "Anna" } });
    fireEvent.keyDown(within(who()).getByRole("textbox"), { key: "Escape" });
    await settle();
    expect(ops()).toHaveLength(1);

    // Leaving the field keeps the name, as Enter does.
    fireEvent.click(within(who()).getByRole("button", { name: "Rename Speaker 1" }));
    fireEvent.change(within(who()).getByRole("textbox"), { target: { value: "Anna" } });
    fireEvent.blur(within(who()).getByRole("textbox"));
    await settle();
    expect(ops()[1]).toEqual({ kind: "renameSpeaker", speakerId: 1, name: "Anna" });
  });

  it("merges one speaker into another", async () => {
    await open();
    const pick = within(who()).getByRole("combobox", { name: "Merge Speaker 2 into another speaker" });
    fireEvent.change(pick, { target: { value: "1" } });
    await settle();
    expect(ops()).toEqual([{ kind: "mergeSpeakers", from: 2, into: 1 }]);
  });

  it("listens: plays the speaker's phrases from the first", async () => {
    await open();
    const audio = screen.getByTestId("record-media") as HTMLAudioElement;
    fireEvent.click(within(who()).getByRole("button", { name: "Listen to Speaker 2" }));
    await settle();
    expect(playing.has(audio)).toBe(true);
    // The first phrase of the second speaker is at 20 s; the sound starts a little before.
    expect(audio.currentTime).toBeCloseTo(19.5);
  });
});
