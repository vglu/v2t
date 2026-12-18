/** Card 158: "Try to split this speaker in two": the run, the offer with listening, the consent. */
import { clearMocks, mockConvertFileSrc, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { emit } from "@tauri-apps/api/event";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { row, settings as base } from "../../lib/queueLifecycle/testPorts";
import type { RecordDoc } from "../../lib/record/record";
import { QueuePanel } from "../QueuePanel";

const settings = { ...base, geminiApiKey: "" };
const PATH = "C:\\Out\\first.txt";

let number = 0;
/** One phrase to a paragraph, 10 s apart; `who` is the speaker of each. */
function record(who: number[], more: Partial<RecordDoc> = {}): RecordDoc {
  number += 1;
  return {
    id: `split-${number}`,
    title: "Spring market planning",
    madeBy: "local",
    hasTimes: true,
    hasAudioCopy: true,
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
    ...more,
  };
}

let doc: RecordDoc;
let invoked: Array<{ cmd: string; args: any }> = [];
let run: { resolve: (ids: number[]) => void; reject: (e: string) => void };
const calls = (cmd: string) => invoked.filter((call) => call.cmd === cmd).map((call) => call.args);
const settle = (ms = 30) => act(() => new Promise<void>((r) => setTimeout(r, ms)));
const proto = window.HTMLMediaElement.prototype;
const original = { play: proto.play, pause: proto.pause, load: proto.load };
const playing = new WeakSet<HTMLMediaElement>();

function mount() {
  invoked = [];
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
      if (cmd === "record_clipboard_text") return "text";
      if (cmd === "open_record_media") return { path: "C:\\data\\audio.m4a", kind: "audio", from: "copy" };
      if (cmd === "propose_speaker_split") {
        return new Promise<number[]>((resolve, reject) => (run = { resolve, reject }));
      }
      if (cmd === "cancel_speaker_separation") {
        run.reject("speakers-cancelled: stopped; the record was not changed");
        return null;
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
}

beforeEach(() => {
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
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 30));
  clearMocks();
  proto.play = original.play;
  proto.pause = original.pause;
  proto.load = original.load;
});

async function open(next: RecordDoc) {
  doc = next;
  mount();
  render(<QueuePanel settings={settings} readinessComplete={true} />);
  await settle();
  const feed = screen.getByRole("complementary", { name: "Records" });
  fireEvent.click(within(feed).getByRole("button", { name: /first/ }));
  await settle();
}

const start = () => screen.getByRole("button", { name: "Try to split Speaker 1 in two" });
const ops = () => calls("apply_record_op").map((args) => args.op);

describe("try to split this speaker in two", () => {
  it("offers the phrases of another voice, lets them be heard and moves them on consent", async () => {
    await open(record([1, 1, 1, 1, 1, 2]));
    fireEvent.click(start());
    await settle();
    expect(calls("propose_speaker_split")).toEqual([{ recordId: doc.id, speakerId: 1 }]);
    // Nothing is changed while it listens.
    expect(calls("apply_record_op")).toEqual([]);
    expect(screen.getByText("Listening for a second voice…")).toBeInTheDocument();

    await act(() => emit("speaker-split-progress", { recordId: doc.id, percent: 41.6 }));
    await settle();
    expect(screen.getByText("Listening for a second voice… 42%")).toBeInTheDocument();

    run.resolve([2, 4]);
    await settle();
    expect(
      screen.getByText("2 paragraphs look like a different voice. Move them to a new speaker?"),
    ).toBeInTheDocument();
    expect(calls("apply_record_op")).toEqual([]);

    // Listening before agreeing: the sound plays, and nothing is changed by it.
    fireEvent.click(screen.getByRole("button", { name: "Listen to the paragraphs that look like a different voice" }));
    await settle();
    const media = [...document.querySelectorAll<HTMLMediaElement>("audio, video")];
    expect(media.some((element) => playing.has(element))).toBe(true);
    expect(calls("apply_record_op")).toEqual([]);

    fireEvent.click(screen.getByRole("button", { name: "Move to a new speaker" }));
    await settle();
    expect(ops()).toEqual([{ kind: "assignSpeaker", phrases: [2, 4], to: { kind: "new" } }]);
    expect(screen.queryByText(/look like a different voice/)).toBeNull();
  });

  it("changes nothing on 'Not now'", async () => {
    await open(record([1, 1, 1, 2]));
    fireEvent.click(start());
    await settle();
    run.resolve([2]);
    await settle();
    expect(screen.getByText("1 paragraph looks like a different voice. Move it to a new speaker?")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Not now" }));
    await settle();
    expect(calls("apply_record_op")).toEqual([]);
    expect(screen.queryByText(/different voice/)).toBeNull();
    expect(start()).toBeEnabled();
  });

  it("stops on Stop and changes nothing", async () => {
    await open(record([1, 1, 1, 2]));
    fireEvent.click(start());
    await settle();
    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    await settle();
    expect(calls("cancel_speaker_separation")).toEqual([{ recordId: doc.id }]);
    expect(calls("apply_record_op")).toEqual([]);
    expect(screen.queryByRole("progressbar")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(start()).toBeEnabled();
  });

  it("says when the voice is one, and when the record has no sound", async () => {
    await open(record([1, 1, 1, 2]));
    fireEvent.click(start());
    await settle();
    run.reject("split-one-voice: the phrases of this speaker sound like one voice");
    await settle();
    expect(screen.getByRole("alert").textContent).toBe("These paragraphs sound like one voice. Nothing to split.");
    cleanup();
    await open(record([1, 1, 1, 2], { hasAudioCopy: false }));
    expect(screen.queryByRole("button", { name: "Try to split Speaker 1 in two" })).toBeNull();
  });

  it("offers nothing for a speaker with one phrase", async () => {
    await open(record([1, 2, 2, 2]));
    expect(screen.queryByRole("button", { name: "Try to split Speaker 1 in two" })).toBeNull();
    expect(screen.getByRole("button", { name: "Try to split Speaker 2 in two" })).toBeInTheDocument();
  });
});
