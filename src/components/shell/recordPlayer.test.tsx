/** Card 151: the player of a record. Click the text, hear that place. */
import { clearMocks, mockConvertFileSrc, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { row, settings as base } from "../../lib/queueLifecycle/testPorts";
import type { RecordDoc, RecordMedia } from "../../lib/record/record";
import type { QueueItem } from "../../types/queue";
import { processingOf } from "./processing";
import { QueuePanel } from "../QueuePanel";

const settings = { ...base, geminiApiKey: "" };
const PATH = "C:\\Out\\first.txt";

/** Phrases at the given starts (ms), one paragraph each, 3 s long. */
function record(starts: Array<number | null>, extra: Partial<RecordDoc> = {}): RecordDoc {
  return {
    id: "rec-1",
    title: "Spring market planning",
    madeBy: "local",
    hasTimes: starts.every((start) => start !== null),
    durationMs: 3_600_000,
    speakers: [],
    phrases: starts.map((startMs, i) => ({
      id: i + 1,
      kind: "speech",
      startMs,
      endMs: startMs === null ? null : startMs + 3_000,
      text: `Phrase number ${i + 1}.`,
      speakerId: null,
    })),
    paragraphs: starts.map((startMs, i) => ({
      phraseIds: [i + 1],
      speakerId: null,
      startMs,
      endMs: startMs === null ? null : startMs + 3_000,
    })),
    ...extra,
  };
}

const AUDIO: RecordMedia = { path: "C:\\data\\records\\rec-1\\audio.m4a", kind: "audio", from: "copy" };
const VIDEO: RecordMedia = { path: "C:\\Видео\\созвон.mp4", kind: "video", from: "original" };

let invoked: Array<{ cmd: string; args: unknown }> = [];
let stored: QueueItem[] = [];
let doc: RecordDoc;
let media: (soundOnly: boolean) => RecordMedia;
let scrolled: Element[] = [];
let pauses = 0;

const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 30)));

const proto = window.HTMLMediaElement.prototype;
const original = { play: proto.play, pause: proto.pause };
const playing = new WeakSet<HTMLMediaElement>();

beforeEach(() => {
  invoked = [];
  stored = [row("first", "done", "done", { transcriptPath: PATH })];
  doc = record([300, 12_000, 40_000]);
  media = () => AUDIO;
  scrolled = [];
  pauses = 0;
  localStorage.clear();
  Element.prototype.scrollIntoView = function (this: Element) {
    scrolled.push(this);
  };
  proto.play = function (this: HTMLMediaElement) {
    playing.add(this);
    this.dispatchEvent(new Event("play"));
    return Promise.resolve();
  };
  proto.pause = function (this: HTMLMediaElement) {
    pauses += 1;
    playing.delete(this);
    this.dispatchEvent(new Event("pause"));
  };
  Object.defineProperty(proto, "paused", {
    configurable: true,
    get(this: HTMLMediaElement) {
      return !playing.has(this);
    },
  });
  mockWindows("main");
  mockConvertFileSrc("windows");
  mockIPC((cmd, args) => {
    invoked.push({ cmd, args });
    if (cmd === "load_ui_queue_state") return { items: stored, disk: {} };
    if (cmd === "read_record_text") return "The text of the file.";
    if (cmd === "open_record_for_item") return doc.id;
    if (cmd === "read_record") return doc;
    if (cmd === "record_clipboard_text") return "plain";
    if (cmd === "open_record_media") return media((args as { soundOnly: boolean }).soundOnly);
    return null;
  });
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  proto.play = original.play;
  proto.pause = original.pause;
});

async function open() {
  render(<QueuePanel settings={settings} readinessComplete={true} />);
  await settle();
  const feed = screen.getByRole("complementary", { name: "Records" });
  fireEvent.click(within(feed).getByRole("button", { name: /first/ }));
  await settle();
  await settle();
}

const player = () => screen.getByTestId("record-media") as HTMLMediaElement;
const sheet = () => screen.getByTestId("result-text");
const phrase = (n: number) => within(sheet()).getByText(`Phrase number ${n}.`);
const at = (seconds: number) => {
  player().currentTime = seconds;
  fireEvent.timeUpdate(player());
};
const back = () => screen.queryByRole("button", { name: /Back to current/ });
const key = (code: string, more: KeyboardEventInit = {}, target: Element = document.body) =>
  fireEvent.keyDown(target, { code, ...more });

describe("the player of a record", () => {
  it("asks by the record alone and plays what Rust allowed", async () => {
    await open();

    expect(invoked).toContainEqual({
      cmd: "open_record_media",
      args: { recordId: "rec-1", soundOnly: false },
    });
    expect(player().tagName).toBe("AUDIO");
    expect(player().getAttribute("src")).toContain(encodeURIComponent(AUDIO.path));
    expect(screen.getByRole("button", { name: "Play" })).toBeInTheDocument();
  });

  it("goes half a second before the phrase that was pressed, never before the start", async () => {
    await open();

    fireEvent.click(phrase(2));
    expect(player().currentTime).toBe(11.5);
    expect(player().paused).toBe(false);
    // The pressed phrase is the one marked, though its sound is not there yet.
    expect(phrase(2)).toHaveClass("rt-now");

    fireEvent.click(phrase(1));
    expect(player().currentTime).toBe(0);

    // The time of a paragraph does the same, also from the keyboard.
    fireEvent.click(screen.getByRole("button", { name: "Play from 00:00:40" }));
    expect(player().currentTime).toBe(39.5);
  });

  it("marks the phrase being played", async () => {
    await open();
    expect(sheet().querySelector(".rt-now")).toBeNull();

    fireEvent.play(player());
    at(13);
    expect(phrase(2)).toHaveClass("rt-now");
    at(41);
    expect(phrase(2)).not.toHaveClass("rt-now");
    expect(phrase(3)).toHaveClass("rt-now");
  });

  it("follows the sound until the text is scrolled by hand", async () => {
    await open();
    fireEvent.click(screen.getByRole("button", { name: "Play" }));
    at(13);
    expect(scrolled[scrolled.length - 1]).toBe(phrase(2));
    expect(back()).toBeNull();

    fireEvent.wheel(sheet());
    scrolled = [];
    at(41);
    expect(scrolled).toEqual([]);

    fireEvent.click(back()!);
    expect(scrolled[scrolled.length - 1]).toBe(phrase(3));
    expect(back()).toBeNull();
    at(13);
    expect(scrolled[scrolled.length - 1]).toBe(phrase(2));
  });

  it("plays a record without times, marking nothing", async () => {
    doc = record([null, null]);
    await open();

    fireEvent.click(screen.getByRole("button", { name: "Play" }));
    at(13);
    expect(player().paused).toBe(false);
    expect(sheet().querySelector(".rt-now")).toBeNull();
    fireEvent.click(phrase(2));
    expect(player().currentTime).toBe(13);
  });

  it("is today's screen when there is nothing to play", async () => {
    media = () => {
      throw "record-no-media: this record has nothing to play";
    };
    await open();

    expect(phrase(1)).toBeInTheDocument();
    expect(screen.queryByTestId("record-media")).toBeNull();
    expect(screen.queryByRole("button", { name: "Play" })).toBeNull();
    expect(screen.queryByRole("button", { name: /^Play from/ })).toBeNull();
  });

  it("takes the keys of a player, and leaves a field its own", async () => {
    await open();
    at(100);

    key("Space");
    expect(player().paused).toBe(false);
    key("KeyK");
    expect(player().paused).toBe(true);
    key("ArrowRight");
    expect(player().currentTime).toBe(105);
    key("ArrowLeft");
    expect(player().currentTime).toBe(100);
    key("KeyL");
    expect(player().currentTime).toBe(110);
    key("KeyJ");
    expect(player().currentTime).toBe(100);

    const find = screen.getByRole("searchbox", { name: "Find in text" });
    key("Space", {}, find);
    key("KeyL", {}, find);
    key("ArrowRight", {}, find);
    expect(player().paused).toBe(true);
    expect(player().currentTime).toBe(100);
    key("Space", { ctrlKey: true }, find);
    expect(player().paused).toBe(false);
  });

  it("pauses with Space after a time of the text was pressed", async () => {
    await open();
    const time = screen.getByRole("button", { name: "Play from 00:00:12" });
    fireEvent.click(time);
    expect(player().paused).toBe(false);

    key("Space", {}, time);
    expect(player().paused).toBe(true);
  });

  it("says so at once when the sound itself does not play", async () => {
    await open();

    fireEvent.error(player());
    await settle();
    expect(screen.queryByTestId("record-media")).toBeNull();
    expect(screen.getByText("This file cannot be played here.")).toBeInTheDocument();
  });

  it("remembers the speed", async () => {
    await open();
    fireEvent.change(screen.getByRole("combobox", { name: "Speed" }), { target: { value: "1.5" } });
    expect(player().playbackRate).toBe(1.5);

    cleanup();
    await open();
    expect(player().playbackRate).toBe(1.5);
    expect(screen.getByRole("combobox", { name: "Speed" })).toHaveValue("1.5");
  });

  it("hides the whole left column without stopping, and remembers it", async () => {
    media = () => VIDEO;
    await open();
    fireEvent.click(screen.getByRole("button", { name: "Play" }));
    const video = player();
    expect(video.tagName).toBe("VIDEO");
    expect(video).toBeVisible();
    pauses = 0;

    fireEvent.click(screen.getByRole("button", { name: "Hide panel" }));
    expect(player()).toBe(video);
    expect(video).not.toBeVisible();
    expect(pauses).toBe(0);
    expect(video.paused).toBe(false);
    expect(screen.getByRole("button", { name: "Pause" })).toBeVisible();

    cleanup();
    await open();
    expect(player()).not.toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Show panel" }));
    expect(player()).toBeVisible();
  });

  it("falls back to the sound of a video that does not play, then says so", async () => {
    media = (soundOnly) => (soundOnly ? AUDIO : VIDEO);
    await open();

    fireEvent.error(player());
    await settle();
    expect(invoked).toContainEqual({
      cmd: "open_record_media",
      args: { recordId: "rec-1", soundOnly: true },
    });
    expect(player().tagName).toBe("AUDIO");

    fireEvent.error(player());
    await settle();
    expect(screen.queryByTestId("record-media")).toBeNull();
    expect(screen.getByText("This file cannot be played here.")).toBeInTheDocument();
  });

  it("lets go of the sound before it is deleted", async () => {
    doc = record([12_000], { audioBytes: 1_000_000 });
    let gone = false;
    media = () => {
      if (gone) throw "record-no-media: this record has nothing to play";
      return AUDIO;
    };
    await open();
    player();

    gone = true;
    fireEvent.click(screen.getByRole("button", { name: "Delete audio" }));
    expect(screen.queryByTestId("record-media")).toBeNull();
    await settle();
    expect(screen.queryByRole("button", { name: "Play" })).toBeNull();
  });
});

describe("the download of the sound of a text that is already saved", () => {
  it("is called what it is", () => {
    const item = row("a", "running", "pending", { kind: "url", source: "https://example.com/v" });
    const progress = { phase: "record-audio", message: "Downloading audio for the record…" };

    expect(processingOf(item, progress, false)?.stage).toBe("recordAudio");
  });
});
