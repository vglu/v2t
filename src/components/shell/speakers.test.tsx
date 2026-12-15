/** Card 156: "Separate speakers" on the screen of a record. */
import { clearMocks, mockConvertFileSrc, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { emit } from "@tauri-apps/api/event";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { row, settings as base } from "../../lib/queueLifecycle/testPorts";
import type { RecordDoc } from "../../lib/record/record";
import type { ComponentsStore } from "../../lib/useComponents";
import { QueuePanel } from "../QueuePanel";

const settings = { ...base, geminiApiKey: "" };
const PATH = "C:\\Out\\first.txt";

let number = 0;
/** A new record each time: the window keeps the state of a run per record. */
function record(more: Partial<RecordDoc> = {}): RecordDoc {
  number += 1;
  return {
    id: `speakers-${number}`,
    title: "Spring market planning",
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
    ...more,
  };
}

/** The record as the store has it after the separation was applied. */
const separated = (doc: RecordDoc): RecordDoc => ({
  ...doc,
  revision: doc.revision! + 1,
  canUndo: true,
  speakers: [
    { id: 1, name: null, ordinal: 1 },
    { id: 2, name: null, ordinal: 2 },
  ],
  phrases: doc.phrases.map((p, i) => ({ ...p, speakerId: i + 1 })),
  paragraphs: [
    { phraseIds: [1], speakerId: 1, startMs: 0, endMs: 3_000 },
    { phraseIds: [2], speakerId: 2, startMs: 10_000, endMs: 13_000 },
  ],
});

let doc: RecordDoc;
let invoked: Array<{ cmd: string; args: any }> = [];
/** The store has not answered the apply yet. */
let applying: Promise<void> | undefined;
/** Stop reaches a run that has already stored its result. */
let tooLate = false;
/** The answer of the run that is going. */
let run: { resolve: (id: number) => void; reject: (e: string) => void };

const calls = (cmd: string) => invoked.filter((call) => call.cmd === cmd).map((call) => call.args);
const settle = (ms = 30) => act(() => new Promise<void>((r) => setTimeout(r, ms)));

beforeEach(() => {
  doc = record();
  invoked = [];
  applying = undefined;
  tooLate = false;
  localStorage.clear();
  Element.prototype.scrollIntoView = () => {};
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
      if (cmd === "separate_speakers") {
        return new Promise<number>((resolve, reject) => (run = { resolve, reject }));
      }
      if (cmd === "cancel_speaker_separation") {
        if (!tooLate) run.reject("speakers-cancelled: stopped; the record was not changed");
        return null;
      }
      if (cmd === "apply_record_op" && applying) {
        return applying.then(() => {
          doc = separated(doc);
          return doc.revision;
        });
      }
      if (cmd === "apply_record_op") {
        if (args.baseRevision !== doc.revision) throw "record-revision-conflict: changed";
        doc = separated(doc);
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
  await settle();
}

/** The store of the components with the one of the speakers. */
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
  } as unknown as ComponentsStore & { update: ReturnType<typeof vi.fn> };
}

const panel = () => screen.getByRole("complementary", { name: "Separate speakers" });
const start = () => within(panel()).getByRole("button", { name: "Separate speakers" });
const count = () =>
  within(panel()).getByRole<HTMLInputElement>("spinbutton", {
    name: "How many people spoke? (optional)",
  });

describe("separating the speakers of a record", () => {
  it("runs with the number asked for, shows the progress and labels the paragraphs", async () => {
    await open(components("downloaded"));
    fireEvent.change(count(), { target: { value: "2" } });
    fireEvent.click(start());
    await settle();
    expect(calls("separate_speakers")).toEqual([{ recordId: doc.id, speakers: 2 }]);

    // Before the first figure (conversion and segmentation take minutes) no "0%" is shown.
    expect(panel().textContent).toContain("Separating speakers…");
    expect(panel().textContent).not.toContain("%");
    expect(within(panel()).getByRole("progressbar")).not.toHaveAttribute("value");

    await act(() => emit("speakers-progress", { recordId: "another", percent: 90 }));
    await act(() => emit("speakers-progress", { recordId: doc.id, percent: 40.4 }));
    await settle();
    expect(panel().textContent).toContain("Separating speakers… 40%");
    expect(within(panel()).getByRole("progressbar")).toHaveAttribute("value", "40");
    expect(calls("apply_record_op")).toEqual([]);

    run.resolve(7);
    await settle();
    expect(calls("apply_record_op")).toEqual([
      { recordId: doc.id, baseRevision: 0, op: { kind: "applySeparation", separationId: 7 } },
    ]);
    const text = screen.getByTestId("result-text");
    expect(text.textContent).toContain("Speaker 1");
    expect(text.textContent).toContain("Speaker 2");
    expect(screen.getByText("Done: 2 speakers found")).toBeInTheDocument();
  });

  it("stops on Stop and changes nothing", async () => {
    await open(components("downloaded"));
    fireEvent.click(start());
    await settle();
    expect(calls("separate_speakers")).toEqual([{ recordId: doc.id, speakers: null }]);
    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    await settle();
    expect(calls("cancel_speaker_separation")).toEqual([{ recordId: doc.id }]);
    expect(calls("apply_record_op")).toEqual([]);
    expect(screen.queryByRole("progressbar")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(start()).toBeEnabled();
  });

  it("does not apply a result that was already stored when Stop was pressed", async () => {
    tooLate = true;
    await open(components("downloaded"));
    fireEvent.click(start());
    await settle();
    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    await settle();
    run.resolve(5);
    await settle();
    expect(calls("apply_record_op")).toEqual([]);
    expect(screen.queryByRole("progressbar")).toBeNull();
    expect(start()).toBeEnabled();
  });

  it("offers no Stop while the result is being applied", async () => {
    let answer = () => {};
    applying = new Promise<void>((resolve) => (answer = resolve));
    await open(components("downloaded"));
    fireEvent.click(start());
    await settle();
    run.resolve(5);
    await settle();
    expect(calls("apply_record_op")).toHaveLength(1);
    expect(within(panel()).getByRole("progressbar")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Stop" })).toBeNull();
    answer();
    await settle();
    expect(screen.getByText("Done: 2 speakers found")).toBeInTheDocument();
  });

  it("says that the record's audio is needed", async () => {
    doc = record({ hasAudioCopy: false });
    await open(components("downloaded"));
    fireEvent.click(start());
    await settle();
    expect(within(panel()).getByRole("alert").textContent).toBe(
      "Separating speakers needs the record's audio. Make the record again.",
    );
    expect(calls("separate_speakers")).toEqual([]);
  });

  it("offers to install the component when it is missing", async () => {
    const store = components(null);
    await open(store);
    fireEvent.click(start());
    await settle();
    expect(calls("separate_speakers")).toEqual([]);
    expect(panel().textContent).toContain("66 MB");
    fireEvent.click(within(panel()).getByRole("button", { name: "Install" }));
    expect(store.update).toHaveBeenCalledWith("speakers");
  });

  it("says why a run failed", async () => {
    await open(components("downloaded"));
    fireEvent.click(start());
    await settle();
    run.reject("speakers-busy: speakers are being told apart already");
    await settle();
    expect(within(panel()).getByRole("alert").textContent).toMatch(/another record/);
  });

  it("keeps the run going when the record is left and applies it", async () => {
    await open(components("downloaded"));
    fireEvent.click(start());
    await settle();
    fireEvent.click(
      within(screen.getByRole("complementary", { name: "Records" })).getByRole("button", {
        name: "New record",
      }),
    );

    await settle();
    run.resolve(3);
    await settle();
    expect(calls("apply_record_op")).toHaveLength(1);
  });

  it("does not offer it for a text without times", async () => {
    doc = record({ hasTimes: false });
    await open(components("downloaded"));
    expect(screen.queryByRole("button", { name: "Separate speakers" })).toBeNull();
  });
});
