/** Card 151: the player of a record. Click the text, hear that place. */
import { clearMocks, mockConvertFileSrc, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { StrictMode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { row, settings as base } from "../../lib/queueLifecycle/testPorts";
import type { RecordDoc, RecordMedia } from "../../lib/record/record";
import type { QueueItem } from "../../types/queue";
import { processingOf } from "./processing";
import { QueuePanel } from "../QueuePanel";
import { RecordTranscript } from "./RecordTranscript";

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
let media: (soundOnly: boolean) => RecordMedia | Promise<RecordMedia>;
let replies: Record<string, (args: Record<string, unknown>) => unknown> = {};
let scrolled: Element[] = [];
let pauses = 0;

const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 30)));
/** A press on the text waits to see that it is not the first of two. */
const waited = () => act(() => new Promise<void>((r) => setTimeout(r, 350)));

const proto = window.HTMLMediaElement.prototype;
const original = { play: proto.play, pause: proto.pause, load: proto.load };
const playing = new WeakSet<HTMLMediaElement>();

beforeEach(() => {
  invoked = [];
  stored = [row("first", "done", "done", { transcriptPath: PATH })];
  doc = record([300, 12_000, 40_000]);
  media = () => AUDIO;
  replies = {};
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
  proto.load = () => {};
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
    return replies[cmd]?.(args as Record<string, unknown>) ?? null;
  });
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  proto.play = original.play;
  proto.pause = original.pause;
  proto.load = original.load;
  vi.restoreAllMocks();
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
  // Card 169: small helps for the person who has not met the player yet.
  it("says on the text that a press listens, and for how long the skip buttons go", async () => {
    await open();

    const line = phrase(2).closest("p")!;
    expect(line).toHaveAttribute("title", "Click to listen from here");
    expect(document.querySelector(".rt-text--playable")).not.toBeNull();
    expect(screen.getByRole("button", { name: "Back 10 seconds" })).toHaveAttribute(
      "title",
      "Back 10 seconds. J (10 seconds), ← (5 seconds)",
    );
    expect(screen.getByRole("button", { name: "Forward 10 seconds" })).toHaveAttribute(
      "title",
      "Forward 10 seconds. L (10 seconds), → (5 seconds)",
    );
  });

  it("tells the side panel from the video by what each one hides", async () => {
    media = () => VIDEO;
    await open();

    fireEvent.click(screen.getByRole("button", { name: "More actions" }));
    const panel = screen.getByRole("button", { name: "Hide side panel" });
    expect(panel).toHaveAttribute(
      "title",
      "Hides the whole side column: video, player and speakers. The sound keeps playing.",
    );
    const video = screen.getByRole("button", { name: "Hide video" });
    expect(video).toHaveAttribute("title", "Hides only the picture. The player stays and the sound keeps playing.");
    fireEvent.click(video);
    expect(screen.getByRole("button", { name: "Show video" })).toHaveAttribute(
      "title",
      "Shows the picture again.",
    );
  });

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
    await waited();
    expect(player().currentTime).toBe(11.5);
    expect(player().paused).toBe(false);
    // The pressed phrase is the one marked, though its sound is not there yet.
    expect(phrase(2)).toHaveClass("rt-now");

    fireEvent.click(phrase(1));
    await waited();
    expect(player().currentTime).toBe(0);

    // The time of a paragraph does the same, also from the keyboard.
    fireEvent.click(screen.getByRole("button", { name: "Play from 00:00:40" }));
    expect(player().currentTime).toBe(39.5);
  });

  // Card 153: a video cut from a stream, whose clock starts at 9.94 s.
  it("counts from the first sound of a file whose clock does not start at zero", async () => {
    media = () => ({ ...VIDEO, soundStartMs: 9_940 });
    await open();

    fireEvent.click(phrase(2));
    await waited();
    expect(player().currentTime).toBeCloseTo(21.44, 3);
    expect(phrase(2)).toHaveClass("rt-now");

    fireEvent.click(phrase(1));
    await waited();
    expect(player().currentTime).toBeCloseTo(9.94, 3);

    // The place of the file at 22 s is 12.06 s of the recording.
    fireEvent.play(player());
    at(22);
    expect(phrase(2)).toHaveClass("rt-now");
    expect(document.querySelector(".rt-clock")).toHaveTextContent(/^00:00:12 \//);

    // Five seconds back from there, and never before the first sound.
    key("ArrowLeft");
    expect(player().currentTime).toBeCloseTo(17, 3);
    for (let i = 0; i < 3; i++) key("ArrowLeft");
    expect(player().currentTime).toBeCloseTo(9.94, 3);
  });

  // WebView2 on an MP4 whose clock starts late gives the length of the file as
  // its duration, though the file's clock runs on past it.
  it("keeps the whole recording within reach when the duration leaves the late start out", async () => {
    doc = record([300, 55_000], { durationMs: 60_000 });
    media = () => ({ ...VIDEO, soundStartMs: 9_940 });
    await open();
    Object.defineProperty(player(), "duration", { configurable: true, value: 60.064 });
    fireEvent(player(), new Event("durationchange"));

    expect(document.querySelector(".rt-clock")).toHaveTextContent(/\/ 00:01:00$/);
    fireEvent.click(phrase(2));
    await waited();
    expect(player().currentTime).toBeCloseTo(64.44, 3);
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

  it("offers no way back before anything was played", async () => {
    await open();
    fireEvent.wheel(sheet());
    expect(back()).toBeNull();
    // Once something is heard, there is a place to go back to.
    fireEvent.click(screen.getByRole("button", { name: "Play" }));
    at(13);
    expect(back()).not.toBeNull();
  });

  it("plays a record without times, marking nothing", async () => {
    doc = record([null, null]);
    await open();

    fireEvent.click(screen.getByRole("button", { name: "Play" }));
    at(13);
    expect(player().paused).toBe(false);
    expect(sheet().querySelector(".rt-now")).toBeNull();
    fireEvent.click(phrase(2));
    await waited();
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

    fireEvent.click(screen.getByRole("button", { name: "More actions" }));
    fireEvent.click(screen.getByRole("button", { name: "Hide side panel" }));
    expect(player()).toBe(video);
    expect(video).not.toBeVisible();
    expect(pauses).toBe(0);
    expect(video.paused).toBe(false);
    expect(screen.getByRole("button", { name: "Pause" })).toBeVisible();

    cleanup();
    await open();
    expect(player()).not.toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "More actions" }));
    fireEvent.click(screen.getByRole("button", { name: "Show side panel" }));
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

describe("the player, after the review", () => {
  const selected = (words: string) =>
    vi.spyOn(window, "getSelection").mockReturnValue({ toString: () => words } as Selection);

  it("does not play on a double click that selects a word", async () => {
    await open();
    at(100);

    fireEvent.click(phrase(2), { detail: 1 });
    fireEvent.click(phrase(2), { detail: 2 });
    await waited();
    expect(player().currentTime).toBe(100);
    expect(player().paused).toBe(true);
  });

  it("goes back when the second click of a double click comes late", async () => {
    await open();
    at(100);

    fireEvent.click(phrase(2), { detail: 1 });
    await waited();
    fireEvent.click(phrase(2), { detail: 2 });
    expect(player().currentTime).toBe(100);
    expect(player().paused).toBe(true);
  });

  it("does not play on a click that only clears a selection", async () => {
    await open();
    at(100);

    const selection = selected("Phrase");
    fireEvent.mouseDown(phrase(2), { detail: 1 });
    selection.mockReturnValue({ toString: () => "" } as Selection);
    fireEvent.click(phrase(2), { detail: 1 });
    await waited();
    expect(player().currentTime).toBe(100);
    expect(player().paused).toBe(true);
  });

  it("keeps the focus in the record after Back to current", async () => {
    await open();
    fireEvent.click(screen.getByRole("button", { name: "Play" }));
    at(13);
    fireEvent.wheel(sheet());

    back()!.focus();
    fireEvent.click(back()!);
    expect(sheet()).toHaveFocus();
  });

  it("does not flip play and pause while a key is held, and still seeks", async () => {
    await open();
    at(100);

    key("Space");
    key("Space", { repeat: true });
    key("KeyK", { repeat: true });
    key("Space", { ctrlKey: true, repeat: true });
    expect(player().paused).toBe(false);
    key("ArrowRight", { repeat: true });
    expect(player().currentTime).toBe(105);
  });

  it("follows again after the phrase being played was pressed", async () => {
    await open();
    fireEvent.click(screen.getByRole("button", { name: "Play" }));
    at(13);
    fireEvent.click(phrase(2));
    await waited();

    at(41);
    scrolled = [];
    at(13);
    expect(scrolled[scrolled.length - 1]).toBe(phrase(2));
  });

  it("keeps the player when the sound is deleted while the original video plays", async () => {
    doc = record([12_000], { audioBytes: 1_000_000 });
    media = () => VIDEO;
    await open();
    const video = player();
    fireEvent.click(screen.getByRole("button", { name: "Play" }));
    pauses = 0;

    fireEvent.click(screen.getByRole("button", { name: "Delete audio" }));
    expect(player()).toBe(video);
    await settle();
    expect(player()).toBe(video);
    expect(pauses).toBe(0);
  });

  it("does not bring the deleted sound back with a late answer", async () => {
    doc = record([12_000], { audioBytes: 1_000_000 });
    let answer: (media: RecordMedia) => void = () => {};
    let asked = 0;
    media = () => {
      asked += 1;
      if (asked > 1) throw "record-no-media: this record has nothing to play";
      return new Promise<RecordMedia>((resolve) => (answer = resolve));
    };
    await open();

    fireEvent.click(screen.getByRole("button", { name: "Delete audio" }));
    await settle();
    await act(async () => answer(AUDIO));
    await settle();
    expect(screen.queryByTestId("record-media")).toBeNull();
  });

  it("lets the file go when the player leaves the screen, also under StrictMode", () => {
    const view = render(
      <StrictMode>
        <RecordTranscript doc={record([0])} media={{ src: "asset://a.m4a", kind: "audio", copy: true }} />
      </StrictMode>,
    );
    const element = player();
    expect(element.getAttribute("src")).toBe("asset://a.m4a");

    view.unmount();
    expect(element.getAttribute("src")).toBeNull();
  });
});

describe("the download of the sound of a text that is already saved", () => {
  it("is called what it is", () => {
    const item = row("a", "running", "pending", { kind: "url", source: "https://example.com/v" });
    const progress = { phase: "record-audio", message: "Downloading audio for the record…" };

    expect(processingOf(item, progress, false)?.stage).toBe("recordAudio");
  });
});

const PLAYBACK: RecordMedia = {
  path: "C:\\data\\records\\rec-1\\playback.mp4",
  kind: "video",
  from: "playback",
};
const calls = (cmd: string) => invoked.filter((call) => call.cmd === cmd).map((call) => call.args);
const locate = () => screen.queryByRole("button", { name: "Locate file…" });

describe("media the window cannot play (card 152)", () => {
  it("asks for a copy of a video that does not play, and plays the copy", async () => {
    let made = false;
    media = () => (made ? PLAYBACK : VIDEO);
    replies.make_playback_copy = () => {
      made = true;
      return { soundOnly: false, savedBytes: 3 * 1024 * 1024 };
    };
    await open();

    fireEvent.error(player());
    await settle();

    expect(calls("make_playback_copy")).toEqual([{ recordId: "rec-1", soundOnly: false }]);
    expect(player().getAttribute("src")).toContain("playback.mp4");
    expect(screen.getByTestId("record-audio")).toHaveTextContent("3 MB");
  });

  it("takes only the sound when the picture of the copy does not play either", async () => {
    let soundOnly = false;
    media = (only) => (only ? AUDIO : PLAYBACK);
    replies.make_playback_copy = (args) => {
      soundOnly = args.soundOnly as boolean;
      return { soundOnly: true, savedBytes: 1 };
    };
    await open();

    fireEvent.error(player());
    await settle();

    expect(soundOnly).toBe(true);
    expect(player().tagName).toBe("AUDIO");

    // Sound that fails has nothing to give way to.
    fireEvent.error(player());
    await settle();
    expect(calls("make_playback_copy")).toHaveLength(1);
    expect(screen.getByText("This file cannot be played here.")).toBeInTheDocument();
  });

  it("makes the copy of an MP3 before anything is played", async () => {
    let made = false;
    media = () =>
      made
        ? { ...PLAYBACK, path: "C:\\data\\records\\rec-1\\playback.m4a", kind: "audio" }
        : { path: "C:\\голос.mp3", kind: "audio", from: "original", wantsCopy: true };
    let finish: () => void = () => {};
    replies.make_playback_copy = () =>
      new Promise((resolve) => {
        finish = () => {
          made = true;
          resolve({ soundOnly: true, savedBytes: 1 });
        };
      });
    await open();

    expect(screen.queryByTestId("record-media")).toBeNull();
    expect(screen.getByText("Preparing a copy that can be played…")).toBeInTheDocument();
    await act(async () => finish());
    await settle();

    expect(player().getAttribute("src")).toContain("playback.m4a");
    expect(screen.queryByText("Preparing a copy that can be played…")).toBeNull();
  });

  it("calls the copy off when its record is left, and only then", async () => {
    stored.push(row("second", "done", "done", { transcriptPath: "C:\\Out\\second.txt" }));
    media = () => ({ path: "C:\\voice.mp3", kind: "audio", from: "original", wantsCopy: true });
    replies.make_playback_copy = () => new Promise(() => {});
    await open();
    expect(calls("cancel_playback_copy")).toEqual([]);

    const feed = screen.getByRole("complementary", { name: "Records" });
    fireEvent.click(within(feed).getByRole("button", { name: /second/ }));
    await settle();

    expect(calls("cancel_playback_copy")).toEqual([{ recordId: "rec-1" }]);
  });

  it("plays the MP3 itself when no copy could be made", async () => {
    media = () => ({ path: "C:\\voice.mp3", kind: "audio", from: "original", wantsCopy: true });
    replies.make_playback_copy = () => {
      throw "record-copy-failed: ffmpeg not found";
    };
    await open();
    await settle();

    expect(player().getAttribute("src")).toContain("voice.mp3");
  });

  it("does not make the copy again right after the audio was deleted", async () => {
    doc = record([12_000], { audioBytes: 1_000_000 });
    let gone = false;
    media = () =>
      gone ? { path: "C:\\voice.mp3", kind: "audio", from: "original", wantsCopy: true } : PLAYBACK;
    await open();

    gone = true;
    fireEvent.click(screen.getByRole("button", { name: "Delete audio" }));
    await settle();
    await settle();
    fireEvent.error(player());
    await settle();

    expect(calls("make_playback_copy")).toEqual([]);
  });

  it("offers to locate a moved original beside the sound, and takes it", async () => {
    let found = false;
    media = () => (found ? VIDEO : { ...AUDIO, originalMissing: true });
    replies.locate_record_media = () => {
      found = true;
      return true;
    };
    await open();
    expect(screen.getByText("The original file is not where it was.")).toBeInTheDocument();

    fireEvent.click(locate()!);
    await settle();

    expect(calls("locate_record_media")).toEqual([{ recordId: "rec-1" }]);
    expect(player().tagName).toBe("VIDEO");
    expect(locate()).toBeNull();
  });

  it("says that the file picked is a different one, and nothing when none was picked", async () => {
    media = () => {
      throw "record-original-missing: the original file is not where it was";
    };
    let answer: () => unknown = () => false;
    replies.locate_record_media = () => answer();
    await open();
    expect(screen.queryByTestId("record-media")).toBeNull();

    fireEvent.click(locate()!);
    await settle();
    expect(screen.queryByText("This is a different file.")).toBeNull();

    answer = () => {
      throw "record-different-file: This is a different file";
    };
    fireEvent.click(locate()!);
    await settle();
    expect(screen.getByText("This is a different file.")).toBeInTheDocument();
    expect(locate()).toBeEnabled();
  });
});
