/** Card 154: fix a typo right in the text. A press still listens; "Edit" or F2 types. */
import { clearMocks, mockConvertFileSrc, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { emit } from "@tauri-apps/api/event";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { row, settings as base } from "../../lib/queueLifecycle/testPorts";
import type { RecordDoc, RecordPhrase } from "../../lib/record/record";
import { HeldCloseNotice } from "../HeldCloseNotice";
import { QueuePanel } from "../QueuePanel";

const settings = { ...base, geminiApiKey: "" };
const PATH = "C:\\Out\\first.txt";

let number = 0;
/** A new record each time: the window keeps one editor per record. */
function record(phrases: Array<Partial<RecordPhrase> & { text: string }>): RecordDoc {
  number += 1;
  return {
    id: `edit-${number}`,
    title: "Spring market planning",
    madeBy: "local",
    hasTimes: true,
    durationMs: 60_000,
    revision: 0,
    canUndo: false,
    canRedo: false,
    speakers: [],
    phrases: phrases.map((phrase, i) => ({
      id: i + 1,
      kind: "speech",
      startMs: i * 10_000,
      endMs: i * 10_000 + 3_000,
      speakerId: null,
      ...phrase,
    })),
    paragraphs: [
      { phraseIds: [1, 2], speakerId: null, startMs: 0, endMs: 13_000 },
      { phraseIds: [3], speakerId: null, startMs: 20_000, endMs: 23_000 },
    ],
  };
}

let doc: RecordDoc;
let history: RecordPhrase[][];
let future: RecordPhrase[][];
let invoked: Array<{ cmd: string; args: any }> = [];

const calls = (cmd: string) => invoked.filter((call) => call.cmd === cmd).map((call) => call.args);
const settle = (ms = 30) => act(() => new Promise<void>((r) => setTimeout(r, ms)));
const proto = window.HTMLMediaElement.prototype;
const original = { play: proto.play, pause: proto.pause, load: proto.load };
const playing = new WeakSet<HTMLMediaElement>();

function change(phrases: RecordPhrase[]) {
  doc = {
    ...doc,
    phrases,
    revision: doc.revision! + 1,
    canUndo: history.length > 0,
    canRedo: future.length > 0,
  };
  return doc.revision;
}

beforeEach(() => {
  doc = record([{ text: "Helo there." }, { text: "How are you?" }, { text: "Fine." }]);
  history = [];
  future = [];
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
        history.push(doc.phrases);
        future = [];
        return change(
          doc.phrases.map((p) => {
            const by = args.op.texts.find((t: any) => t.phraseId === p.id);
            return by ? { ...p, text: by.text } : p;
          }),
        );
      }
      if (cmd === "undo_record" && history.length) {
        const before = history.pop()!;
        future.push(doc.phrases);
        return change(before);
      }
      if (cmd === "redo_record" && future.length) {
        const next = future.pop()!;
        history.push(doc.phrases);
        return change(next);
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
  render(
    <>
      <QueuePanel settings={settings} readinessComplete={true} />
      <HeldCloseNotice />
    </>,
  );
  await settle();
  const feed = screen.getByRole("complementary", { name: "Records" });
  fireEvent.click(within(feed).getByRole("button", { name: /first/ }));
  await settle();
}

const text = () => screen.getByTestId("result-text");
const paragraph = (start: string) =>
  within(text()).getByRole("button", { name: `Play from ${start}` }).closest<HTMLElement>(".rt-para")!;
const editButton = (start: string) =>
  within(paragraph(start)).getByRole("button", { name: `Edit the paragraph at ${start}` });
const field = () => screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Text of the paragraph" });
const noField = () => screen.queryByRole("textbox", { name: "Text of the paragraph" });
const audio = () => screen.getByTestId("record-media") as HTMLAudioElement;
const type = (value: string) => fireEvent.change(field(), { target: { value } });
const key = (code: string, more: object = {}) => fireEvent.keyDown(field(), { code, key: code, ...more });

async function edit(start = "00:00:00") {
  fireEvent.click(editButton(start));
  await settle();
}

describe("editing the text of a record", () => {
  // First in the file: the window listens for the close once.
  it("saves what is typed when the window is closing, and says it did", async () => {
    await open();
    await edit();
    type("Hello there. How are you?");
    await settle();
    expect(calls("record_edits_pending")).toEqual([{ pending: true }]);
    await act(() => emit("flush-edits"));
    await settle();

    expect(calls("apply_record_op")).toHaveLength(1);
    expect(calls("record_edits_flushed")).toEqual([{ saved: true }]);

    // A save that fails: the window stays and says what would be lost.
    const real = window.__TAURI_INTERNALS__.invoke;
    window.__TAURI_INTERNALS__.invoke = (cmd: string, args: any, options: any) =>
      cmd === "apply_record_op"
        ? Promise.reject("records database: disk is full")
        : real(cmd, args, options);
    const held = () => screen.queryByRole("dialog", { name: "The window was not closed" });
    const closeAsked = async () => {
      await act(() => emit("flush-edits"));
      await settle();
    };
    type("Hello there. How are we?");
    await closeAsked();
    expect(calls("record_edits_flushed")[1]).toEqual({ saved: false });
    const shown = within(held()!).getByRole<HTMLTextAreaElement>("textbox");
    expect(shown.value).toBe("Hello there. How are we?");
    expect(held()!.textContent).toContain("Spring market planning");
    expect(held()!.textContent).toMatch(/close it again.*lost/i);

    // Put away: the next close is held, and says it, again.
    const marks = calls("record_edits_pending").length;
    fireEvent.click(within(held()!).getByRole("button", { name: "Keep the window open" }));
    await settle();
    expect(held()).toBeNull();
    expect(calls("record_edits_pending").slice(marks)).toEqual([{ pending: true }]);
    await closeAsked();
    expect(held()).toBeTruthy();

    // Saving once more, when it can be done, takes the message away.
    fireEvent.click(within(held()!).getByRole("button", { name: "Try to save again" }));
    await settle();
    expect(held()).toBeTruthy();
    window.__TAURI_INTERNALS__.invoke = real;
    fireEvent.click(within(held()!).getByRole("button", { name: "Try to save again" }));
    await settle();
    expect(held()).toBeNull();
    expect(doc.phrases[1].text).toBe("How are we?");
  });

  it("opens the field by the button or F2; a press on the text still only listens", async () => {
    await open();
    fireEvent.click(within(text()).getByText("Fine."));
    await settle(350);
    expect(noField()).toBeNull();
    expect(audio().currentTime).toBe(19.5);

    await edit();
    expect(field().value).toBe("Helo there. How are you?");
    expect(document.activeElement).toBe(field());
    // The field stands instead of the text, not beside it.
    expect(paragraph("00:00:00").querySelectorAll("[data-phrase]")).toHaveLength(0);
    // Typing is not listening: the sound waits.
    expect(audio().paused).toBe(true);
    expect(screen.getByText(/The text file in the folder does not change/)).toBeTruthy();

    key("Escape");
    await settle();
    expect(noField()).toBeNull();
    const own = paragraph("00:00:20");
    expect(own.tabIndex).toBe(0);
    fireEvent.keyDown(own, { key: "F2", code: "F2" });
    await settle();
    expect(field().value).toBe("Fine.");
  });

  it("plays a focused paragraph on Enter", async () => {
    await open();
    fireEvent.keyDown(paragraph("00:00:20"), { key: "Enter", code: "Enter" });
    await settle();
    expect(audio().currentTime).toBe(19.5);
    expect(audio().paused).toBe(false);
  });

  it("typing and pressing in the field do not move the sound", async () => {
    await open();
    fireEvent.click(within(text()).getByRole("button", { name: "Play from 00:00:20" }));
    await edit();
    const at = audio().currentTime;
    for (const code of ["Space", "KeyK", "KeyJ", "KeyL", "ArrowLeft", "ArrowRight"]) key(code);
    fireEvent.click(field());
    type("Hello there. How are you?");
    await settle(1_200);
    expect(audio().currentTime).toBe(at);
    expect(audio().paused).toBe(true);
    // The player keys that hold in a field still work.
    key("Space", { ctrlKey: true });
    expect(audio().paused).toBe(false);
    // And another paragraph is heard with a press, the field staying.
    fireEvent.click(within(text()).getByText("Fine."));
    await settle(350);
    expect(audio().currentTime).toBe(19.5);
    expect(field()).toBeTruthy();
  });

  it("saves only the changed phrase, says so, copies it and plays the same place", async () => {
    await open();
    await edit();
    type("Hello there. How are you?");
    await settle(1_200);
    expect(calls("apply_record_op")).toEqual([
      {
        recordId: doc.id,
        baseRevision: 0,
        op: { kind: "setTexts", texts: [{ phraseId: 1, text: "Hello there." }] },
      },
    ]);
    expect(within(paragraph("00:00:00")).getByText("Saved")).toBeTruthy();
    expect(calls("record_edits_pending")).toEqual([{ pending: true }, { pending: false }]);

    fireEvent.click(screen.getByRole("button", { name: "Done" }));
    await settle();
    expect(noField()).toBeNull();
    expect(document.activeElement).toBe(paragraph("00:00:00"));
    expect(within(text()).getByText("Hello there.")).toBeTruthy();
    expect(calls("record_clipboard_text").length).toBeGreaterThan(1);

    fireEvent.click(within(text()).getByText("Hello there."));
    await settle(350);
    expect(audio().currentTime).toBe(0);
  });

  // Card 169: after "Saved", what the two buttons do is said, not guessed.
  it("says what Done and Put back do once the text is saved", async () => {
    await open();
    await edit();
    expect(screen.getByRole("button", { name: "Save" })).toHaveAttribute("title", "Saves the text and closes the field.");
    expect(screen.queryByRole("button", { name: "Done" })).toBeNull();
    type("Hello there. How are you?");
    await settle(1_200);
    expect(within(paragraph("00:00:00")).getByText("Saved")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Save" })).toBeNull();
    const done = screen.getByRole("button", { name: "Done" });
    expect(done).toHaveAttribute("title", "The text is already saved. This only closes the field.");
    const revert = screen.getByRole("button", { name: "Put back" });
    expect(revert).toHaveAttribute(
      "title",
      "Closes the field and puts the paragraph back as it was before you began to edit.",
    );
    // Typing again makes it a plain Save once more.
    type("Hello there. How are we?");
    expect(screen.getByRole("button", { name: "Save" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Cancel" })).toBeTruthy();
  });

  it("tells undo and redo of the text from the steps through the search", async () => {
    await open();
    await edit();
    type("Hello there. How are you?");
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await settle();
    const undo = screen.getByRole("button", { name: "Undo" });
    const redo = screen.getByRole("button", { name: "Redo" });
    expect(undo).toHaveTextContent("Undo");
    expect(redo).toHaveTextContent("Redo");
    expect(undo).toHaveAttribute("title", "Undo the last change to the text (Ctrl+Z)");
    expect(redo).toHaveAttribute("title", "Redo the change to the text (Ctrl+Y)");
  });

  it("makes Edit a button that is easy to hit", async () => {
    await open();
    const button = within(paragraph("00:00:00")).getByRole("button", { name: /^Edit/ });
    expect(button).toHaveClass("rt-edit");
    const css = readFileSync(resolve(__dirname, "RecordTranscript.css"), "utf8");
    const rule = css.match(/\.rt-para button\.rt-edit \{([^}]*)\}/)?.[1] ?? "";
    expect(Number(rule.match(/min-height:\s*(\d+)px/)?.[1])).toBeGreaterThanOrEqual(32);
    // The note under the field is read at 14px in full ink, not a small grey aside.
    const note = css.match(/\.rt-edit-note \{([^}]*)\}/)?.[1] ?? "";
    expect(Number(note.match(/font:\s*(\d+)px/)?.[1])).toBeGreaterThanOrEqual(14);
    expect(note).toContain("color: var(--ink)");
  });

  it("saves on leaving the field, and Ctrl+Enter closes it", async () => {
    await open();
    await edit();
    type("Hello there. How are you?");
    fireEvent.blur(field());
    await settle();
    expect(calls("apply_record_op")).toHaveLength(1);
    type("Hello there. How are we?");
    key("Enter", { ctrlKey: true });
    await settle();
    expect(calls("apply_record_op")).toHaveLength(2);
    expect(noField()).toBeNull();
  });

  it("keeps the text on Esc, saving what is pending", async () => {
    await open();
    await edit();
    type("Hello there. How are you?");
    key("Escape");
    await settle();
    expect(noField()).toBeNull();
    expect(calls("apply_record_op")).toHaveLength(1);
    expect(within(text()).getByText("Hello there.")).toBeTruthy();
    expect(document.activeElement).toBe(paragraph("00:00:00"));
  });

  it("puts the paragraph back only by the Cancel button", async () => {
    await open();
    await edit();
    type("Hello there. How are you?");
    await settle(1_200);
    fireEvent.click(screen.getByRole("button", { name: "Put back" }));
    await settle();
    expect(noField()).toBeNull();
    expect(within(text()).getByText("Helo there.")).toBeTruthy();
  });

  it("lets no line break into the field", async () => {
    await open();
    await edit();
    expect(key("Enter")).toBe(false);
    expect(key("Enter", { shiftKey: true })).toBe(false);
    type("Hello there.\r\nHow are\nyou?");
    expect(field().value).toBe("Hello there. How are you?");
  });

  /** What the browser does: the value changes, the caret stands after what came. */
  const input = (value: string, caret: number, inputType = "insertText") =>
    fireEvent.input(field(), {
      target: { value, selectionStart: caret, selectionEnd: caret },
      inputType,
    });

  it("keeps the line breaks a text has, and the caret where it is", async () => {
    doc = record([{ text: "apples\nbananas\ncherries" }, { text: "plums" }, { text: "Fine." }]);
    await open();
    await edit();
    input("apples red\nbananas\ncherries plums", 10);
    expect(field().value).toBe("apples red\nbananas\ncherries plums");
    expect(field().selectionStart).toBe(10);
    // What the field's own undo brings back is left as it was.
    input("apples\nbananas\ncherries plums", 6, "deleteContentBackward");
    input("apples\ncherries plums", 6, "deleteContentBackward");
    input("apples\nbananas\ncherries plums", 14, "historyUndo");
    expect(field().value).toBe("apples\nbananas\ncherries plums");
    await settle(1_200);
    expect(doc.phrases[0].text).toBe("apples\nbananas\ncherries");
  });

  it("joins the lines of a paste in the middle and leaves the caret after it", async () => {
    await open();
    await edit();
    // "Helo there. |How are you?"
    input("Helo there. A\r\nB\n\nC How are you?", 12 + "A\nB\n\nC ".length, "insertFromPaste");
    expect(field().value).toBe("Helo there. A B C How are you?");
    expect(field().selectionStart).toBe("Helo there. A B C ".length);
  });

  it("joins only what was put in before a line break the text has", async () => {
    doc = record([{ text: "apples\nbananas" }, { text: "plums" }, { text: "Fine." }]);
    await open();
    await edit();
    field().setSelectionRange(6, 6);
    fireEvent(field(), new InputEvent("beforeinput", { bubbles: true }));
    input("apples\nand pears\nbananas plums", 16, "insertFromPaste");
    expect(field().value).toBe("apples and pears\nbananas plums");
    expect(field().selectionStart).toBe(16);
  });

  it("leaves Esc to the input method while it composes", async () => {
    await open();
    await edit();
    key("Escape", { keyCode: 229 });
    key("Escape", { isComposing: true });
    await settle();
    expect(field()).toBeTruthy();
  });

  it("takes Ctrl+Z and Ctrl+Y by the letter on a latin layout, by the key on another", async () => {
    await open();
    await edit();
    type("Hello there. How are you?");
    await settle(1_200);
    const press = (target: Element, key: string, code: string) =>
      fireEvent.keyDown(target, { key, code, ctrlKey: true });
    // German: the key marked Z stands where an English one has Y.
    press(field(), "z", "KeyY");
    await settle();
    expect(field().value).toBe("Helo there. How are you?");
    press(field(), "y", "KeyZ");
    await settle();
    expect(field().value).toBe("Hello there. How are you?");
    // French: the key marked Z stands where an English one has W.
    press(field(), "z", "KeyW");
    await settle();
    expect(field().value).toBe("Helo there. How are you?");
    // Russian: no latin letter on the key, so the place of the key counts.
    press(field(), "\u043d", "KeyY");
    await settle();
    expect(field().value).toBe("Hello there. How are you?");

    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await settle();
    press(document.body, "z", "KeyY");
    await settle();
    expect(within(text()).getByText("Helo there.")).toBeTruthy();
    press(document.body, "y", "KeyZ");
    await settle();
    expect(within(text()).getByText("Hello there.")).toBeTruthy();
    press(document.body, "\u044f", "KeyZ");
    await settle();
    expect(within(text()).getByText("Helo there.")).toBeTruthy();
  });

  it("copies the text with the edit that is still being saved", async () => {
    await open();
    await edit();
    // Each step waits for the event it needs, never for a time: the save is held until
    // the press is made, and the copy says itself when it is written.
    let wrote: (words: string) => void = () => {};
    const nextCopy = () => new Promise<string>((done) => (wrote = done));
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: {
        writeText: async (words: string) => wrote(words),
        write: async (items: Array<{ data: Record<string, Promise<Blob>> }>) => {
          const blob = await items[0].data["text/plain"];
          const reader = new FileReader();
          reader.onload = () => wrote(reader.result as string);
          reader.readAsText(blob);
        },
      },
    });
    vi.stubGlobal(
      "ClipboardItem",
      class {
        constructor(readonly data: Record<string, Promise<Blob>>) {}
      },
    );
    const real = window.__TAURI_INTERNALS__.invoke;
    let asked = () => {};
    let release = () => {};
    /** The next save: `sent` when the store is asked, answered after `release`. */
    const holdSave = () => {
      const sent = new Promise<void>((done) => (asked = done));
      const held = new Promise<void>((done) => (release = done));
      window.__TAURI_INTERNALS__.invoke = async (cmd: string, args: any, options: any) => {
        if (cmd === "apply_record_op") {
          asked();
          await held;
        }
        return real(cmd, args, options);
      };
      return sent;
    };
    try {
      const copy = screen.getByRole<HTMLButtonElement>("button", { name: "Copy text" });

      // Right after the last key: nothing is sent to the store yet.
      let sent = holdSave();
      let copied = nextCopy();
      type("Hello there. How are you?");
      expect(calls("apply_record_op")).toHaveLength(0);
      fireEvent.click(copy);
      await act(() => sent);
      release();
      expect(await act(() => copied)).toBe("Hello there. How are you? Fine.");

      // Leaving the field sends it; the press comes while it is on the way.
      sent = holdSave();
      copied = nextCopy();
      type("Hello there. How are we?");
      fireEvent.blur(field());
      await act(() => sent);
      expect(copy.disabled).toBe(false);
      fireEvent.click(copy);
      release();
      expect(await act(() => copied)).toBe("Hello there. How are we? Fine.");
    } finally {
      release();
      window.__TAURI_INTERNALS__.invoke = real;
      vi.unstubAllGlobals();
    }
  });

  it("leaves Ctrl+Z to the field until it is saved, then undoes in the store", async () => {
    await open();
    await edit();
    type("Hello there. How are you?");
    // Not prevented: the field undoes it itself.
    expect(key("KeyZ", { ctrlKey: true })).toBe(true);
    expect(calls("undo_record")).toEqual([]);

    await settle(1_200);
    expect(key("KeyZ", { ctrlKey: true })).toBe(false);
    await settle();
    expect(calls("undo_record")).toEqual([{ recordId: doc.id }]);
    expect(field().value).toBe("Helo there. How are you?");

    expect(key("KeyY", { ctrlKey: true })).toBe(false);
    await settle();
    expect(field().value).toBe("Hello there. How are you?");
  });

  it("has buttons and keys for undo and redo outside the field", async () => {
    await open();
    expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
    await edit();
    type("Hello there. How are you?");
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await settle();

    const undo = screen.getByRole<HTMLButtonElement>("button", { name: "Undo" });
    const redo = screen.getByRole<HTMLButtonElement>("button", { name: "Redo" });
    expect(redo.disabled).toBe(true);
    fireEvent.click(undo);
    await settle();
    expect(within(text()).getByText("Helo there.")).toBeTruthy();
    expect(undo.disabled).toBe(true);
    fireEvent.keyDown(document.body, { code: "KeyY", ctrlKey: true });
    await settle();
    expect(within(text()).getByText("Hello there.")).toBeTruthy();
    fireEvent.keyDown(document.body, { code: "KeyZ", ctrlKey: true });
    await settle();
    expect(within(text()).getByText("Helo there.")).toBeTruthy();
  });

  it("saves what is typed when the record is left before the second is over", async () => {
    await open();
    await edit();
    type("Hello there. How are you?");
    cleanup();
    await settle();
    expect(calls("apply_record_op")).toHaveLength(1);
  });

  it("shows that a change was not saved and keeps the text", async () => {
    await open();
    await edit();
    doc = { ...doc, revision: 0 };
    const real = window.__TAURI_INTERNALS__.invoke;
    window.__TAURI_INTERNALS__.invoke = (cmd: string, args: any, options: any) =>
      cmd === "apply_record_op"
        ? Promise.reject("records database: disk is full")
        : real(cmd, args, options);
    type("Hello there. How are you?");
    await settle(1_200);
    expect(screen.getByRole("alert").textContent).toMatch(/Not saved/);
    expect(field().value).toBe("Hello there. How are you?");

    window.__TAURI_INTERNALS__.invoke = real;
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await settle();
    expect(noField()).toBeNull();
    expect(within(text()).getByText("Hello there.")).toBeTruthy();
  });

  it("does not let a span that was not recognised be typed into", async () => {
    doc = record([
      { text: "Before it." },
      { text: "", kind: "lost", lost: { fromMs: 10_000, toMs: 13_000, unrecoverable: false } },
      { text: "After it." },
    ]);
    await open();
    await edit();
    expect(field().value).toBe("Before it.");
    expect(within(paragraph("00:00:00")).getByText(/not transcribed/)).toBeTruthy();
  });
});

declare global {
  interface Window {
    __TAURI_INTERNALS__: any;
  }
}
