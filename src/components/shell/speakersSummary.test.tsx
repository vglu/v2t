/** Card 214: in the "summary" mode the speakers are told apart by themselves. */
import { clearMocks, mockConvertFileSrc, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { row, settings as base } from "../../lib/queueLifecycle/testPorts";
import type { RecordDoc } from "../../lib/record/record";
import type { ComponentsStore } from "../../lib/useComponents";
import { QueuePanel } from "../QueuePanel";

const settings = { ...base, geminiApiKey: "" };
const PATH = "C:\\Out\\first.txt";

let number = 0;
function record(): RecordDoc {
  number += 1;
  return {
    id: `auto-${number}`,
    title: "Planning call",
    madeBy: "local",
    hasTimes: true,
    hasAudioCopy: true,
    durationMs: 60_000,
    revision: 0,
    canUndo: false,
    canRedo: false,
    speakers: [],
    phrases: [
      { id: 1, kind: "speech", startMs: 0, endMs: 3_000, text: "Hello there.", speakerId: null },
      { id: 2, kind: "speech", startMs: 10_000, endMs: 13_000, text: "Fine.", speakerId: null },
    ],
    paragraphs: [{ phraseIds: [1, 2], speakerId: null, startMs: 0, endMs: 13_000 }],
  };
}

/** What the store makes of the operations the window sends. */
function applied(before: RecordDoc, op: any): RecordDoc {
  const doc = { ...before, revision: before.revision! + 1, canUndo: true };
  if (op.kind === "applySeparation") {
    return {
      ...doc,
      speakers: [
        { id: 1, name: null, ordinal: 1 },
        { id: 2, name: null, ordinal: 2 },
      ],
      phrases: doc.phrases.map((p, i) => ({ ...p, speakerId: i + 1 })),
      paragraphs: [
        { phraseIds: [1], speakerId: 1, startMs: 0, endMs: 3_000 },
        { phraseIds: [2], speakerId: 2, startMs: 10_000, endMs: 13_000 },
      ],
    };
  }
  if (op.kind === "renameSpeaker") {
    return {
      ...doc,
      speakers: doc.speakers.map((s) => (s.id === op.speakerId ? { ...s, name: op.name } : s)),
    };
  }
  return doc;
}

let doc: RecordDoc;
let scenario: "summary" | "text";
/** A summary is kept on disk: the text then stands folded under it. */
let kept = false;
let invoked: Array<{ cmd: string; args: any }> = [];
const calls = (cmd: string) => invoked.filter((call) => call.cmd === cmd).map((call) => call.args);
const settle = (ms = 30) => act(() => new Promise<void>((r) => setTimeout(r, ms)));

beforeEach(() => {
  doc = record();
  scenario = "summary";
  kept = false;
  invoked = [];
  localStorage.clear();
  Element.prototype.scrollIntoView = () => {};
  mockWindows("main");
  mockConvertFileSrc("windows");
  mockIPC(
    (cmd, args: any) => {
      invoked.push({ cmd, args });
      if (cmd === "load_ui_queue_state") {
        return { items: [row("first", "done", "done", { transcriptPath: PATH, scenario })], disk: {} };
      }
      if (cmd === "find_brief_result" && kept) {
        return { data: "C:\\Out\\first.brief.json", pdf: null, markdown: null, timed: null };
      }
      if (cmd === "read_brief_result" && kept) {
        return {
          summary: "The team agreed on a date.",
          purpose: "",
          decisions: [],
          tasks: [],
          openQuestions: [],
          madeBy: { provider: "gemini", model: "m", host: "generativelanguage.googleapis.com" },
          incomplete: { withoutFrames: false, transcriptGaps: false, missingParts: [] },
        };
      }
      if (cmd === "read_record_text") return "The text of the file.";
      if (cmd === "open_record_for_item") return doc.id;
      if (cmd === "read_record") return structuredClone(doc);
      if (cmd === "record_clipboard_text") return "text";
      if (cmd === "separate_speakers") return 7;
      if (cmd === "apply_record_op") {
        doc = applied(doc, args.op);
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
});

async function open(components?: ComponentsStore) {
  render(<QueuePanel settings={settings} readinessComplete={true} components={components} />);
  await settle();
  const feed = screen.getByRole("complementary", { name: "Records" });
  fireEvent.click(within(feed).getByRole("button", { name: /first/ }));
  await settle(80);
}

function components(source: "downloaded" | null) {
  return {
    components: [{ name: "speakers", source, sizeBytes: 66 * 1024 * 1024 }],
    models: [],
    running: {},
    problems: {},
    loaded: true,
    refresh: vi.fn(async () => {}),
    update: vi.fn(async () => true),
    cancel: vi.fn(async () => {}),
  } as unknown as ComponentsStore;
}

describe("speakers in the summary mode", () => {
  it("tells the speakers apart without a click, and the text shows them", async () => {
    await open(components("downloaded"));
    expect(calls("separate_speakers")).toEqual([{ recordId: doc.id, speakers: null }]);
    expect(calls("apply_record_op").map((c) => c.op.kind)).toEqual(["applySeparation"]);
    const text = screen.getByTestId("result-text");
    expect(text.textContent).toContain("Speaker 1");
    expect(text.textContent).toContain("Speaker 2");
  });

  it("works while the text stands folded under a kept summary", async () => {
    kept = true;
    await open(components("downloaded"));
    expect(screen.queryByTestId("result-text")).toBeNull();
    expect(calls("separate_speakers")).toEqual([{ recordId: doc.id, speakers: null }]);
    expect(screen.getByTestId("speakers-auto").textContent).toContain("2 speakers");
  });

  it("is asked once for a record, not again after it was done", async () => {
    await open(components("downloaded"));
    await settle(80);
    expect(calls("separate_speakers")).toHaveLength(1);
  });

  it("renames a speaker and the text shows the name", async () => {
    await open(components("downloaded"));
    const who = screen.getByRole("complementary", { name: "Who spoke when" });
    fireEvent.click(within(who).getByRole("button", { name: "Rename Speaker 2" }));
    const field = within(who).getByRole("textbox", { name: "Name of Speaker 2" });
    fireEvent.change(field, { target: { value: "Oleg" } });
    fireEvent.keyDown(field, { key: "Enter" });
    await settle();
    const text = screen.getByTestId("result-text");
    expect(text.textContent).toContain("Oleg");
    expect(text.textContent).not.toContain("Speaker 2");
  });

  it("offers the download on the spot when the component is missing, and runs nothing", async () => {
    await open(components(null));
    expect(calls("separate_speakers")).toEqual([]);
    expect(screen.getByRole("button", { name: "Install" })).toBeInTheDocument();
  });

  it("leaves a text record alone", async () => {
    scenario = "text";
    await open(components("downloaded"));
    expect(calls("separate_speakers")).toEqual([]);
  });

  it("does not run for a record that has speakers already", async () => {
    doc = applied(doc, { kind: "applySeparation" });
    await open(components("downloaded"));
    expect(calls("separate_speakers")).toEqual([]);
  });
});
