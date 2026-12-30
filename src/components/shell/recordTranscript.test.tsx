/** Card 146: the screen of a record with timed text, read from the record store. */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import i18n from "i18next";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { row, settings as base } from "../../lib/queueLifecycle/testPorts";
import type { RecordDoc } from "../../lib/record/record";
import type { QueueItem } from "../../types/queue";
import type { AppSettings } from "../../types/settings";
import { HelpSheet } from "../HelpSheet";
import { Dialog } from "../Modal";
import { QueuePanel } from "../QueuePanel";
import { RecordTranscript } from "./RecordTranscript";

const settings = { ...base, geminiApiKey: "" };
const PATH = "C:\\Out\\first.txt";

/** `count` paragraphs of one phrase each, a minute apart. */
function record(count: number, speakers = 0, extra: Partial<RecordDoc> = {}): RecordDoc {
  const numbers = Array.from({ length: count }, (_, i) => i);
  return {
    id: "rec-1",
    title: "Spring market planning",
    madeBy: "local",
    hasTimes: true,
    durationMs: count * 60_000,
    speakers: Array.from({ length: speakers }, (_, i) => ({ id: i + 1, name: null, ordinal: i + 1 })),
    phrases: numbers.map((i) => ({
      id: i + 1,
      kind: "speech",
      startMs: i * 60_000,
      endMs: i * 60_000 + 30_000,
      text: `Phrase number ${i + 1}.`,
      speakerId: speakers ? (i % speakers) + 1 : null,
    })),
    paragraphs: numbers.map((i) => ({
      phraseIds: [i + 1],
      speakerId: speakers ? (i % speakers) + 1 : null,
      startMs: i * 60_000,
      endMs: i * 60_000 + 30_000,
    })),
    ...extra,
  };
}

let invoked: Array<{ cmd: string; args: unknown }> = [];
let stored: QueueItem[] = [];
let doc: RecordDoc | null = record(3);
let fileReply: () => unknown = () => "The text of the file.";
let lookup: () => unknown = () => "rec-1";
let writeText = vi.fn(async (_text: string) => {});
let scrolled: Element[] = [];
let refused = false;
let deleteRefused = false;

const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 30)));

beforeEach(() => {
  invoked = [];
  stored = [row("first", "done", "done", { transcriptPath: PATH })];
  doc = record(3);
  fileReply = () => "The text of the file.";
  lookup = () => (doc ? doc.id : null);
  writeText = vi.fn(async (_text: string) => {});
  scrolled = [];
  refused = false;
  deleteRefused = false;
  localStorage.clear();
  Element.prototype.scrollIntoView = function (this: Element) {
    scrolled.push(this);
  };
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
  mockWindows("main");
  mockIPC((cmd, args) => {
    invoked.push({ cmd, args });
    if (cmd === "load_ui_queue_state") return { items: stored, disk: {} };
    if (cmd === "read_record_text") return fileReply();
    if (cmd === "open_record_for_item") return lookup();
    if (cmd === "read_record") return doc;
    if (cmd === "record_clipboard_text") {
      if (refused) throw "Saved records could not be opened.";
      return (args as { stamps: boolean }).stamps ? "[00:00:00] stamped" : "plain";
    }
    if (cmd === "delete_record_audio" && deleteRefused) throw "delete audio: in use";
    return null;
  });
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

/** What the panel asked to save; the settings it shows stay as given until a reopen. */
let persisted: AppSettings[] = [];

async function open(shown: AppSettings = settings) {
  persisted = [];
  // Like the app: what is saved comes back as the settings.
  function Held() {
    const [held, setHeld] = useState(shown);
    return (
      <QueuePanel
        settings={held}
        readinessComplete={true}
        onPersistSettings={(next) => {
          persisted.push(next);
          setHeld(next);
        }}
      />
    );
  }
  render(<Held />);
  await settle();
  const feed = screen.getByRole("complementary", { name: "Records" });
  fireEvent.click(within(feed).getByRole("button", { name: /first/ }));
  await settle();
  await settle();
}

const sheet = () => screen.getByTestId("result-text");
const copy = () => screen.getByRole("button", { name: "Copy text" });
/** "Copy with times" is an item of "Copy ▾": the list is opened first. */
const times = () => {
  if (!screen.queryByRole("group", { name: "Copy options" })) {
    fireEvent.click(screen.getByRole("button", { name: "Copy options" }));
  }
  return screen.getByRole("button", { name: "Copy with times" });
};

describe("a finished record with a stored record", () => {
  it("shows the paragraphs of the record with their times, not the file", async () => {
    await open();

    expect(invoked).toContainEqual({
      cmd: "open_record_for_item",
      args: { itemId: "first", track: 1, path: PATH },
    });
    expect(invoked).toContainEqual({ cmd: "read_record", args: { recordId: "rec-1" } });
    expect(sheet()).toHaveTextContent("[00:00:00]");
    expect(sheet()).toHaveTextContent("[00:02:00]");
    expect(sheet()).toHaveTextContent("Phrase number 3.");
    expect(sheet()).not.toHaveTextContent("The text of the file.");
  });

  it("copies without times unless asked; 'with times' in the menu is one copy and saves nothing", async () => {
    await open();

    fireEvent.click(copy());
    await settle();
    expect(invoked).toContainEqual({
      cmd: "record_clipboard_text",
      args: {
        recordId: "rec-1",
        stamps: false,
        speakerLabel: "Speaker {n}",
        lostLabel: "[This part was not transcribed: {from}–{to}]",
      },
    });
    expect(writeText).toHaveBeenLastCalledWith("plain");

    fireEvent.click(times());
    await settle();
    expect(writeText).toHaveBeenLastCalledWith("[00:00:00] stamped");

    // Card 211: the main button is as before, and no setting (or browser copy) was written.
    fireEvent.click(screen.getByRole("button", { name: /Copy text|Copied/ }));
    await settle();
    expect(writeText).toHaveBeenLastCalledWith("plain");
    expect(persisted).toEqual([]);
    expect(localStorage.getItem("v2t.record.copyWithTimes")).toBeNull();
  });

  it("the main button follows the setting, not the browser's storage", async () => {
    localStorage.setItem("v2t.record.copyWithTimes", "1");
    await open();
    fireEvent.click(copy());
    await settle();
    expect(writeText).toHaveBeenLastCalledWith("plain");
    cleanup();

    await open({ ...settings, copyWithTimestamps: true });
    fireEvent.click(copy());
    await settle();
    expect(writeText).toHaveBeenLastCalledWith("[00:00:00] stamped");
  });

  it("names speakers only where the record has them", async () => {
    await open();
    expect(sheet()).not.toHaveTextContent("Speaker");
    cleanup();

    doc = record(2, 2);
    doc.speakers[0].name = "Maya";
    await open();
    expect(sheet()).toHaveTextContent("Maya");
    expect(sheet()).toHaveTextContent("Speaker 2");
  });

  it("shows a span that was not recognised in plain words on a line of its own", async () => {
    doc = record(2);
    doc.phrases[1] = {
      ...doc.phrases[1],
      kind: "lost",
      text: "[lost 00:00:25-00:00:28 — ASR loop collapsed]",
      lost: { fromMs: 25_000, toMs: 28_000, unrecoverable: false },
    };
    doc.paragraphs = [{ phraseIds: [1, 2], speakerId: null, startMs: 0, endMs: 90_000 }];
    await open();

    const plain = "[This part was not transcribed: 00:00:25–00:00:28]";
    const line = within(sheet()).getByText(plain, { selector: "p, p *" }).closest("p")!;
    expect(line.textContent).toBe(plain);
    expect(sheet()).not.toHaveTextContent("ASR loop");
    // The search reads what is on the screen.
    fireEvent.change(screen.getByRole("searchbox", { name: "Find in text" }), {
      target: { value: "not transcribed" },
    });
    expect(screen.getByTestId("find-count")).toHaveTextContent("1 of 1");
  });

  it("shows the record when its file is gone, and says so", async () => {
    fileReply = () => {
      throw "transcript-missing: gone";
    };
    await open();

    expect(sheet()).toHaveTextContent("Phrase number 1.");
    expect(copy()).toBeEnabled();
    expect(screen.getByTestId("text-problem")).toHaveTextContent("The file with this text is gone");
    expect(screen.queryByRole("button", { name: "Open text file" })).toBeNull();
    expect(screen.getByRole("button", { name: "Make it again" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Make it again" })).toHaveAccessibleDescription(
      /./,
    );
    expect(screen.getByRole("button", { name: "Check again" })).toBeInTheDocument();
  });

  it("writes to the clipboard during the click itself", async () => {
    await open();
    expect(invoked.map((call) => call.cmd)).toContain("record_clipboard_text");

    fireEvent.click(copy());
    // No waiting: WebKit allows the clipboard only while the click is handled.
    expect(writeText).toHaveBeenCalledWith("plain");
    await settle();
  });

  it("says copying failed when the text could not be made", async () => {
    refused = true;
    await open();

    fireEvent.click(copy());
    await settle();
    expect(writeText).not.toHaveBeenCalled();
    expect(screen.getByTestId("copy-status")).not.toBeEmptyDOMElement();
  });

  it("keeps copying and searching together in one bar", async () => {
    doc = record(3, 2);
    await open();

    const bar = screen.getByTestId("result-bar");
    expect(within(bar).getByRole("button", { name: "Copy text" })).toBeInTheDocument();
    // The option is in the menu of the copy button, not a box on the bar (card 210).
    expect(within(bar).queryByRole("checkbox")).toBeNull();
    expect(within(bar).getByRole("button", { name: "Copy options" })).toBeInTheDocument();
    expect(within(bar).getByRole("searchbox", { name: "Find in text" })).toBeInTheDocument();
    expect(within(bar).getByRole("button", { name: "More actions" })).toBeInTheDocument();
  });

  it("says what copying with times changes", async () => {
    await open();
    expect(times()).toHaveAccessibleDescription("Adds the time before each paragraph.");
    cleanup();

    doc = record(2, 2);
    await open();
    expect(times()).toHaveAccessibleDescription(
      "Adds the time before each paragraph. Speaker names are always copied.",
    );
  });

  it("shows the file as before when there is no record", async () => {
    doc = null;
    await open();

    expect(sheet()).toHaveTextContent("The text of the file.");
    expect(screen.queryByRole("checkbox", { name: "Copy with times" })).toBeNull();
    expect(screen.queryByRole("searchbox", { name: "Find in text" })).toBeNull();
  });

  it("says the saved records did not open, and shows the file", async () => {
    lookup = () => {
      throw "records-unavailable: Saved records could not be opened.";
    };
    await open();

    expect(sheet()).toHaveTextContent("The text of the file.");
    expect(screen.getByText(/saved records could not be opened/i)).toBeInTheDocument();
  });

  it("heads a link's record with the title the record has", async () => {
    stored = [
      row("first", "done", "done", {
        transcriptPath: PATH,
        kind: "url",
        source: "https://example.com/watch?v=1",
        displayLabel: "https://example.com/watch?v=1",
      }),
    ];
    render(<QueuePanel settings={settings} readinessComplete={true} />);
    await settle();
    const feed = screen.getByRole("complementary", { name: "Records" });
    fireEvent.click(within(feed).getByRole("button", { name: /example\.com/ }));
    await settle();
    await settle();

    expect(screen.getByTestId("record-title")).toHaveTextContent("Spring market planning");
  });
});

describe("the text of a long record", () => {
  const find = () => screen.getByRole("searchbox", { name: "Find in text" });

  it("keeps only a part of it on the page", () => {
    render(<RecordTranscript doc={record(200)} />);

    expect(sheet()).toHaveTextContent("Phrase number 1.");
    expect(sheet()).not.toHaveTextContent("Phrase number 150.");
  });

  it("finds a word in a part not shown yet and scrolls to it", () => {
    render(<RecordTranscript doc={record(200)} />);

    fireEvent.change(find(), { target: { value: "NUMBER 150." } });

    expect(sheet()).toHaveTextContent("Phrase number 150.");
    const marked = sheet().querySelector("mark.cur")!;
    expect(marked.textContent).toBe("number 150.");
    expect(scrolled).toContain(marked);
    expect(screen.getByTestId("find-count")).toHaveTextContent("1 of 1");
  });

  it("goes to the next and the previous place", () => {
    render(<RecordTranscript doc={record(200)} />);
    fireEvent.change(find(), { target: { value: "number 19" } });
    // 19, and 190 to 199.
    expect(screen.getByTestId("find-count")).toHaveTextContent("1 of 11");
    const current = () => sheet().querySelector("mark.cur")!.closest("p")!.textContent;
    expect(current()).toBe("Phrase number 19.");

    fireEvent.click(screen.getByRole("button", { name: "Next" }));
    expect(current()).toBe("Phrase number 190.");
    fireEvent.click(screen.getByRole("button", { name: "Previous" }));
    fireEvent.click(screen.getByRole("button", { name: "Previous" }));
    expect(current()).toBe("Phrase number 199.");
    fireEvent.keyDown(find(), { key: "Enter" });
    expect(current()).toBe("Phrase number 19.");
  });

  it("finds words that run over two phrases and says when there are none", () => {
    const two = record(2);
    two.paragraphs = [{ phraseIds: [1, 2], speakerId: null, startMs: 0, endMs: 90_000 }];
    render(<RecordTranscript doc={two} />);

    fireEvent.change(find(), { target: { value: "1. Phrase" } });
    expect([...sheet().querySelectorAll("mark")].map((m) => m.textContent).join("|")).toBe(
      "1.| |Phrase",
    );
    fireEvent.change(find(), { target: { value: "nowhere (" } });
    expect(screen.getByTestId("find-count")).toHaveTextContent("Not found");
  });

  it("shows the paragraph a time of the summary points at", () => {
    render(<RecordTranscript doc={record(200)} jump={{ time: "02:00:10", timed: "", seq: 1 }} />);

    const marked = sheet().querySelector(".rt-at")!;
    expect(marked).toHaveTextContent("Phrase number 121.");
    expect(scrolled).toContain(marked);
  });

  it("has no panel without speakers", () => {
    render(<RecordTranscript doc={record(3)} />);
    expect(screen.queryByRole("button", { name: /who spoke/i })).toBeNull();
    expect(screen.queryByRole("complementary", { name: "Who spoke when" })).toBeNull();
  });

  it("hides the whole panel with one button and remembers it", () => {
    render(<RecordTranscript doc={record(4, 2)} />);
    const panel = () => screen.queryByRole("complementary", { name: "Who spoke when" });
    expect(panel()).toHaveTextContent("Speaker 1");
    expect(panel()).toHaveTextContent("50%");

    const more = screen.getByRole("button", { name: "More actions" });
    fireEvent.click(more);
    fireEvent.click(screen.getByRole("button", { name: "Hide side panel" }));
    expect(panel()).toBeNull();
    // The list closes with the press and the keyboard stays on the "⋯" button.
    expect(more).toHaveFocus();
    fireEvent.click(more);
    expect(screen.getByRole("button", { name: "Show side panel" })).toHaveAttribute(
      "aria-expanded",
      "false",
    );

    cleanup();
    render(<RecordTranscript doc={record(4, 2)} />);
    expect(panel()).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "More actions" }));
    fireEvent.click(screen.getByRole("button", { name: "Show side panel" }));
    expect(panel()).not.toBeNull();
  });
});

describe("Ctrl+F on a record", () => {
  const find = () => screen.getByRole("searchbox", { name: "Find in text" });
  /** False when something took the key. */
  const press = (target: Element = document.body) =>
    fireEvent.keyDown(target, { key: "f", code: "KeyF", ctrlKey: true });

  it("goes to the search of the text", () => {
    render(<RecordTranscript doc={record(3)} />);

    expect(press()).toBe(false);
    expect(find()).toHaveFocus();
  });

  it("leaves an open dialog alone", () => {
    render(
      <>
        <RecordTranscript doc={record(3)} />
        <Dialog title="A question" onClose={() => {}}>
          <button type="button">Answer</button>
        </Dialog>
      </>,
    );
    const answer = screen.getByRole("button", { name: "Answer" });
    answer.focus();

    expect(press(answer)).toBe(true);
    expect(answer).toHaveFocus();
  });

  it("leaves the open help alone", () => {
    render(
      <>
        <RecordTranscript doc={record(3)} />
        <HelpSheet open onClose={() => {}} />
      </>,
    );
    const inside = document.activeElement!;
    expect(screen.getByRole("dialog")).toContainElement(inside as HTMLElement);

    expect(press(inside)).toBe(true);
    expect(inside).toHaveFocus();
  });

  it("leaves the key to the screen over the record", () => {
    render(
      <div data-view="settings">
        <RecordTranscript doc={record(3)} />
      </div>,
    );

    expect(press()).toBe(true);
    expect(find()).not.toHaveFocus();
  });

  it("leaves other keys alone", () => {
    render(<RecordTranscript doc={record(3)} />);

    expect(fireEvent.keyDown(document.body, { key: "f", code: "KeyF" })).toBe(true);
    expect(
      fireEvent.keyDown(document.body, { key: "f", code: "KeyF", ctrlKey: true, altKey: true }),
    ).toBe(true);
    expect(find()).not.toHaveFocus();
  });
});

/** Card 148: a text made before 3.0 that had no times. */
describe("an old record without phrase times", () => {
  const NOTE = "No phrase times. Make again to get times, the player and speakers.";
  const old = (text: string, extra: Partial<RecordDoc> = {}): RecordDoc => ({
    ...record(1),
    madeBy: "imported",
    hasTimes: false,
    durationMs: null,
    phrases: [{ id: 1, kind: "speech", startMs: null, endMs: null, text, speakerId: null }],
    paragraphs: [{ phraseIds: [1], speakerId: null, startMs: null, endMs: null }],
    ...extra,
  });
  const shown = () => [...sheet().querySelectorAll("p")].map((p) => p.textContent);

  it("says why there are no times and offers none", async () => {
    doc = old("Just the words.");
    await open();

    expect(screen.getByText(NOTE)).toBeInTheDocument();
    expect(sheet()).toHaveTextContent("Just the words.");
    expect(sheet()).not.toHaveTextContent("[00:");
    expect(screen.queryByRole("checkbox", { name: "Copy with times" })).toBeNull();
  });

  it("says nothing of it for a new record, or for a picture", async () => {
    doc = old("Just the words.", { madeBy: "cloud" });
    await open();
    expect(screen.queryByText(NOTE)).toBeNull();
    cleanup();

    doc = old("Read from a scan.");
    stored = [row("first", "done", "done", { transcriptPath: PATH, source: "C:\\scan.pdf" })];
    await open();
    expect(screen.queryByText(NOTE)).toBeNull();
  });

  // Card 221: a record of the API has no "Make again" button.
  it("does not send a record of the API to a button it lacks", async () => {
    doc = old("Just the words.");
    stored = [row("first", "done", "done", { transcriptPath: PATH, api: true })];
    await open();
    expect(screen.getByText("No phrase times, so there is no player and no speakers.")).toBeInTheDocument();
    expect(screen.queryByText(NOTE)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /Save as/ }));
    expect(screen.getByText("This record has no phrase times, so there are no subtitles.")).toBeInTheDocument();
    expect(document.body).not.toHaveTextContent(/make (it )?again/i);
  });

  it("keeps the lines of the file and breaks a very long one at a sentence", async () => {
    const sentence = `${"word ".repeat(60).trim()}. `;
    doc = old(`[SPEAKER 1]: hello\r\n[SPEAKER 2]: hi\n${sentence.repeat(5).trim()}`);
    await open();

    const paragraphs = shown();
    expect(paragraphs.slice(0, 2)).toEqual(["[SPEAKER 1]: hello", "[SPEAKER 2]: hi"]);
    expect(paragraphs).toHaveLength(5);
    expect(paragraphs.slice(2).join(" ")).toBe(sentence.repeat(5).trim());
  });

  it("finds words in a text shown that way", async () => {
    doc = old("First line\nsecond line with a needle.");
    await open();

    fireEvent.change(screen.getByRole("searchbox", { name: "Find in text" }), { target: { value: "needle" } });
    await settle();

    expect(sheet().querySelector("mark.cur")?.textContent).toBe("needle");
  });
});

describe("the word for a speaker without a name", () => {
  afterEach(async () => {
    await act(async () => {
      await i18n.changeLanguage("en");
    });
  });

  it("is one phrase of the language, here and in the copied text", async () => {
    await act(async () => {
      await i18n.changeLanguage("ru");
    });
    doc = record(2, 2);
    render(<QueuePanel settings={settings} readinessComplete={true} />);
    await settle();
    fireEvent.click(screen.getByRole("button", { name: /first/ }));
    await settle();
    await settle();

    expect(sheet()).toHaveTextContent("Говорящий 2");
    const asked = invoked.find((call) => call.cmd === "record_clipboard_text")!;
    expect(asked.args).toMatchObject({ speakerLabel: "Говорящий {n}" });
  });
});

describe("the saved audio of a record (card 150)", () => {
  afterEach(async () => {
    await act(async () => {
      await i18n.changeLanguage("en");
    });
  });
  const line = () => screen.queryByTestId("record-audio");
  const remove = () => screen.getByRole("button", { name: "Delete audio" });

  it("shows its size and deletes it, the text stays", async () => {
    doc = record(3, 0, { audioBytes: 52 * 1024 * 1024 + 200_000 });
    await open();
    expect(line()).toHaveTextContent("Audio saved · 52 MB");

    fireEvent.click(remove());
    await settle();

    expect(invoked).toContainEqual({ cmd: "delete_record_audio", args: { recordId: "rec-1" } });
    expect(line()).toHaveTextContent("Saved audio deleted. The text stays.");
    expect(line()).toHaveFocus();
    expect(screen.queryByRole("button", { name: "Delete audio" })).toBeNull();
    expect(sheet()).toHaveTextContent("[00:02:00]");
    expect(sheet()).toHaveTextContent("Phrase number 3.");
  });

  it("names a small size in KB and keeps the button when deleting fails", async () => {
    doc = record(1, 0, { audioBytes: 40 * 1024 });
    deleteRefused = true;
    await open();
    expect(line()).toHaveTextContent("Audio saved · 40 kB");

    fireEvent.click(remove());
    await settle();

    expect(line()).toHaveTextContent("Could not delete the audio. Try again.");
    expect(remove()).toBeEnabled();
  });

  it("is not mentioned on a record without audio", async () => {
    await open();
    expect(line()).toBeNull();
  });

  it("is told in the words and units of the language", async () => {
    await act(async () => {
      await i18n.changeLanguage("ru");
    });
    doc = record(1, 0, { audioBytes: 52 * 1024 * 1024 });
    render(<QueuePanel settings={settings} readinessComplete={true} />);
    await settle();
    fireEvent.click(screen.getByRole("button", { name: /first/ }));
    await settle();
    await settle();

    expect(line()).toHaveTextContent(/Звук сохранён · 52\sМБ/);
    expect(screen.getByRole("button", { name: "Удалить звук" })).toBeInTheDocument();
  });
});

describe("card 155: find and replace beside the text", () => {
  it("opens the panel, counts the matches over the whole record and brings a phrase into view", async () => {
    await i18n.changeLanguage("en");
    render(<RecordTranscript doc={record(200)} />);

    fireEvent.click(screen.getByRole("button", { name: "Find and replace" }));
    const panel = screen.getByRole("region", { name: "Find and replace" });
    fireEvent.change(within(panel).getByRole("textbox", { name: "Find" }), {
      target: { value: "number 150." },
    });

    expect(within(panel).getByTestId("replace-count")).toHaveTextContent("Matches: 1, in 1 phrases");
    expect(within(panel).getByRole("button", { name: "Replace all (1)" })).toBeEnabled();
    // The phrase is far from the page: the list is the only place that shows it.
    expect(screen.getByTestId("result-text")).not.toHaveTextContent("Phrase number 150.");
    fireEvent.click(within(within(panel).getByRole("list")).getAllByRole("button")[0]);
    expect(scrolled.some((el) => el.getAttribute("data-phrase") === "150")).toBe(true);
    // Counting changes nothing.
    expect(invoked.some((call) => call.cmd === "apply_record_op")).toBe(false);
  });
});
