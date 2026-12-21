/** Card 166: key frames of the video of a record, beside the paragraphs they belong to. */
import { clearMocks, mockConvertFileSrc, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { row, settings as base } from "../../lib/queueLifecycle/testPorts";
import type { KeyFrames } from "../../lib/record/frames";
import type { RecordDoc, RecordMedia } from "../../lib/record/record";
import type { QueueItem } from "../../types/queue";
import { QueuePanel } from "../QueuePanel";

const settings = { ...base, geminiApiKey: "" };
const PATH = "C:\\Out\\first.txt";
const VIDEO: RecordMedia = { path: "C:\\Видео\\созвон.mp4", kind: "video", from: "original" };
const frame = (ms: number) => ({
  ms,
  path: `C:\\data\\records\\rec-1\\frames\\${String(ms).padStart(9, "0")}.jpg`,
});

function record(starts: number[]): RecordDoc {
  return {
    id: "rec-1",
    title: "Spring market planning",
    madeBy: "local",
    hasTimes: true,
    durationMs: 3_600_000,
    speakers: [],
    phrases: starts.map((startMs, i) => ({
      id: i + 1,
      kind: "speech",
      startMs,
      endMs: startMs + 3_000,
      text: `Phrase number ${i + 1}.`,
      speakerId: null,
    })),
    paragraphs: starts.map((startMs, i) => ({
      phraseIds: [i + 1],
      speakerId: null,
      startMs,
      endMs: startMs + 3_000,
    })),
  };
}

let invoked: Array<{ cmd: string; args: unknown }> = [];
let stored: QueueItem[] = [];
let doc: RecordDoc;
let media: RecordMedia;
let replies: Record<string, (args: Record<string, unknown>) => unknown> = {};

const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 30)));
const proto = window.HTMLMediaElement.prototype;
const original = { play: proto.play, pause: proto.pause, load: proto.load };

beforeEach(() => {
  invoked = [];
  stored = [row("first", "done", "done", { transcriptPath: PATH })];
  doc = record([300, 12_000, 40_000]);
  media = VIDEO;
  replies = {};
  localStorage.clear();
  Element.prototype.scrollIntoView = () => {};
  proto.play = () => Promise.resolve();
  proto.pause = () => {};
  proto.load = () => {};
  mockWindows("main");
  mockConvertFileSrc("windows");
  mockIPC((cmd, args) => {
    invoked.push({ cmd, args });
    if (cmd === "load_ui_queue_state") return { items: stored, disk: {} };
    if (cmd === "read_record_text") return "The text of the file.";
    if (cmd === "open_record_for_item") return doc.id;
    if (cmd === "read_record") return doc;
    if (cmd === "record_clipboard_text") return "plain";
    if (cmd === "open_record_media") return media;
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

const listed = (value: KeyFrames) => {
  replies.record_key_frames = () => value;
};
const sheet = () => screen.getByTestId("result-text");
const para = (n: number) =>
  within(sheet()).getByText(`Phrase number ${n}.`).closest<HTMLElement>(".rt-para")!;
/** The frames are an item of the "⋯" menu: it is opened first. */
const moreOpen = () => {
  const more = screen.queryByRole("button", { name: "More actions" });
  if (more && more.getAttribute("aria-expanded") !== "true") fireEvent.click(more);
};
const showButton = () => {
  moreOpen();
  return screen.queryByRole("button", { name: "Show key frames" });
};
const player = () => screen.getByTestId("record-media") as HTMLMediaElement;

describe("key frames of a record", () => {
  it("offers the button only for a record that has a video", async () => {
    listed({ hasVideo: false, frames: [] });
    await open();
    expect(invoked).toContainEqual({ cmd: "record_key_frames", args: { recordId: "rec-1" } });
    expect(showButton()).toBeNull();
  });

  it("offers nothing when Rust does not answer", async () => {
    replies.record_key_frames = () => {
      throw new Error("records-unavailable");
    };
    await open();
    expect(showButton()).toBeNull();
    // The text is there all the same.
    expect(screen.getByText("Phrase number 1.")).toBeInTheDocument();
  });

  it("makes the frames on the button, shows the work, and puts each at its paragraph", async () => {
    listed({ hasVideo: true, frames: [] });
    let done: (value: KeyFrames) => void = () => {};
    replies.extract_record_frames = () =>
      new Promise<KeyFrames>((resolve) => {
        done = resolve;
      });
    await open();
    expect(document.querySelector(".rt-frames")).toBeNull();

    fireEvent.click(showButton()!);
    await settle();

    expect(invoked).toContainEqual({ cmd: "extract_record_frames", args: { recordId: "rec-1" } });
    expect(screen.getByText("Making key frames…")).toBeInTheDocument();
    expect(showButton()).toBeNull();

    await act(async () => {
      done({ hasVideo: true, frames: [frame(5_000), frame(13_000), frame(14_500), frame(41_000)] });
    });
    await settle();

    expect(screen.queryByText("Making key frames…")).toBeNull();
    const at = (n: number) =>
      [...para(n).querySelectorAll<HTMLImageElement>(".rt-frames img")].map((i) => i.getAttribute("src"));
    // 5 s is in the first paragraph (300 ms .. 3.3 s) or nearest to its start.
    expect(at(1)).toHaveLength(1);
    expect(at(2)).toHaveLength(2);
    expect(at(3)).toHaveLength(1);
    expect(at(2)[0]).toContain(encodeURIComponent(frame(13_000).path));
    moreOpen();
    expect(screen.getByRole("button", { name: "Hide key frames" })).toBeInTheDocument();
  });

  it("goes to the time of a frame when it is pressed, from the file's own clock", async () => {
    media = { ...VIDEO, soundStartMs: 1_000 };
    listed({ hasVideo: true, frames: [frame(14_000)] });
    await open();

    // Frames the record already has are shown without a press.
    const press = within(para(2)).getByRole("button", { name: "Key frame at 00:00:13: play from here" });
    fireEvent.click(press);

    // 14 s of the file is 13 s of the recording; the text under it was not pressed.
    expect(player().currentTime).toBe(14);
    expect(invoked.filter((i) => i.cmd === "extract_record_frames")).toHaveLength(0);
  });

  it("hides the frames and shows them again without making them again", async () => {
    listed({ hasVideo: true, frames: [frame(13_000)] });
    await open();
    expect(document.querySelectorAll(".rt-frames img")).toHaveLength(1);

    moreOpen();
    fireEvent.click(screen.getByRole("button", { name: "Hide key frames" }));
    expect(document.querySelectorAll(".rt-frames img")).toHaveLength(0);

    moreOpen();
    fireEvent.click(screen.getByRole("button", { name: "Show key frames" }));
    await settle();
    expect(document.querySelectorAll(".rt-frames img")).toHaveLength(1);
    expect(invoked.filter((i) => i.cmd === "extract_record_frames")).toHaveLength(0);
  });

  it("calls the work off with the button, and the button comes back", async () => {
    listed({ hasVideo: true, frames: [] });
    replies.extract_record_frames = () => new Promise(() => {});
    await open();
    fireEvent.click(showButton()!);
    await settle();

    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await settle();

    expect(invoked).toContainEqual({ cmd: "cancel_record_frames", args: { recordId: "rec-1" } });
    expect(screen.queryByText("Making key frames…")).toBeNull();
    expect(showButton()).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("calls the work off when the record is left", async () => {
    listed({ hasVideo: true, frames: [] });
    replies.extract_record_frames = () => new Promise(() => {});
    await open();
    fireEvent.click(showButton()!);
    await settle();

    cleanup();
    await settle();

    expect(invoked).toContainEqual({ cmd: "cancel_record_frames", args: { recordId: "rec-1" } });
  });

  it("tells why the frames were not made and lets the button be pressed again", async () => {
    listed({ hasVideo: true, frames: [] });
    replies.extract_record_frames = () => {
      throw "record-frames-failed: ffmpeg not found";
    };
    await open();

    fireEvent.click(showButton()!);
    await settle();

    expect(screen.getByRole("alert")).toHaveTextContent(
      "Could not make key frames: ffmpeg not found",
    );
    expect(showButton()).toBeInTheDocument();
  });

  it("says so when the video has no scene change", async () => {
    listed({ hasVideo: true, frames: [] });
    replies.extract_record_frames = () => ({ hasVideo: true, frames: [] });
    await open();

    fireEvent.click(showButton()!);
    await settle();

    expect(screen.getByText("No scene changes found in this video.")).toBeInTheDocument();
    expect(document.querySelectorAll(".rt-frames img")).toHaveLength(0);
  });
});
