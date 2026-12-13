/** Card 98: the screen of a finished record shows its text and copies it. */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { artifact, harness, row, settings as base, tick } from "../../lib/queueLifecycle/testPorts";
import { paragraphs } from "../../lib/transcriptText";
import type { QueueItem } from "../../types/queue";
import { QueuePanel } from "../QueuePanel";

const settings = { ...base, geminiApiKey: "" };
const TEXT = "Hello there.\r\nThis is the second line.\r\n\r\nA new paragraph.\r\n";
const PATH = "C:\\Out\\first.txt";

let invoked: Array<{ cmd: string; args: unknown }> = [];
let stored: QueueItem[] = [];
let reply: () => unknown = () => TEXT;
let writeText = vi.fn(async (_text: string) => {});

const done = (extra: Partial<QueueItem> = {}) =>
  row("first", "done", "done", { transcriptPath: PATH, ...extra });
const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 30)));

beforeEach(() => {
  invoked = [];
  stored = [done()];
  reply = () => TEXT;
  writeText = vi.fn(async (_text: string) => {});
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
  mockWindows("main");
  mockIPC((cmd, args) => {
    invoked.push({ cmd, args });
    if (cmd === "load_ui_queue_state") return { items: stored, disk: {} };
    if (cmd === "read_record_text") return reply();
    return null;
  });
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

async function open(panelSettings = settings) {
  render(<QueuePanel settings={panelSettings} readinessComplete={true} />);
  await settle();
  const feed = screen.getByRole("complementary", { name: "Records" });
  fireEvent.click(within(feed).getByRole("button", { name: /first/ }));
  await settle();
}

const copy = () => screen.getByRole("button", { name: "Copy text" });
const sheet = () => screen.getByTestId("result-text");

describe("a finished record", () => {
  it("shows the text of its own file, in paragraphs", async () => {
    await open();

    expect(invoked).toContainEqual({
      cmd: "read_record_text",
      args: { itemId: "first", path: PATH },
    });
    const shown = within(sheet()).getAllByText(/./, { selector: "p" });
    expect(shown.map((p) => p.textContent)).toEqual([
      "Hello there. This is the second line.",
      "A new paragraph.",
    ]);
  });

  it("copies the text as the file has it, says so aloud and writes nothing", async () => {
    await open();
    const main = screen.getAllByRole("button").filter((b) => b.classList.contains("primary"));
    expect(main).toEqual([copy()]);
    const before = invoked.length;

    fireEvent.click(copy());
    await settle();

    expect(writeText).toHaveBeenCalledWith(TEXT);
    const said = screen.getByTestId("copy-status");
    expect(said).toHaveAttribute("aria-live", "polite");
    expect(said).toHaveTextContent("Copied");
    // Copying asks the backend for nothing; the queue saving itself is not copying.
    const asked = invoked.slice(before).map((c) => c.cmd);
    expect(asked.filter((cmd) => cmd !== "save_ui_queue")).toEqual([]);
  });

  it("says above the text that the result is an earlier one", async () => {
    // The notice follows the outcome of the run: a result found on disk.
    stored = [done({ reused: true })];
    await open();

    const again = screen.getByText(/already on disk/i);
    const position = again.compareDocumentPosition(sheet());
    expect(position & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("says when the clipboard refuses", async () => {
    writeText = vi.fn(async () => {
      throw new Error("denied");
    });
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
    await open();

    fireEvent.click(copy());
    await settle();

    expect(screen.getByTestId("copy-status")).toHaveTextContent("Could not copy");
  });

  it("offers the summary of a text record when the service is set up", async () => {
    await open({ ...settings, geminiApiKey: "made-up" });
    expect(screen.getByRole("button", { name: "Make a summary" })).toBeEnabled();
  });

  it("says a missing file is missing and what to do", async () => {
    reply = () => {
      throw "transcript-missing: gone";
    };
    await open();

    expect(screen.getByTestId("text-problem")).toHaveTextContent("The file with this text is gone");
    expect(screen.queryByRole("button", { name: "Copy text" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Open text file" })).toBeNull();
    expect(screen.getByRole("button", { name: "Make it again" })).toBeEnabled();

    reply = () => TEXT;
    fireEvent.click(screen.getByRole("button", { name: "Check again" }));
    await settle();
    expect(sheet()).toHaveTextContent("A new paragraph.");
  });

  it.each([
    ["transcript-too-large: big", "too large to show"],
    ["transcript-not-utf8: bytes", "not readable text"],
    ["transcript-outside: no", "outside the results folder"],
    ["anything else", "could not be shown here"],
  ])("explains %s in plain words and keeps the file reachable", async (error, words) => {
    reply = () => {
      throw error;
    };
    await open();

    expect(screen.getByTestId("text-problem")).toHaveTextContent(words);
    expect(screen.getByRole("button", { name: "Open text file" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Show in folder" })).toBeEnabled();
  });

  it.each([
    [{ madeBy: "local" as const }, "on this computer"],
    [{ madeBy: "cloud" as const }, "online service"],
    [
      { transcribe: { status: "done" as const, attempts: 1, detail: "Saved (subs en): x" } },
      "subtitles",
    ],
  ])("says how the text was made: %o", async (extra, words) => {
    stored = [done(extra)];
    await open();
    expect(screen.getByTestId("text-origin")).toHaveTextContent(words);
  });

  it("says nothing about the origin when the record does not know it", async () => {
    await open();
    expect(screen.queryByTestId("text-origin")).toBeNull();
  });

  it("says that a playlist shows the text of one video only", async () => {
    stored = [
      done({
        transcribe: { status: "done", attempts: 1, detail: "Saved 3 transcript file(s); last: x" },
      }),
    ];
    await open();
    expect(screen.getByTestId("text-one-of-many")).toHaveTextContent("last video");
  });
});

const cloudSettings = {
  ...settings,
  transcriptionMode: "httpApi" as const,
  apiBaseUrl: "https://api.openai.com/v1",
};
const localSettings = { ...settings, transcriptionMode: "localWhisper" as const };

describe("what the blogger could not read", () => {
  it("turns the copy button itself into a tick for two seconds", async () => {
    await open();
    const button = copy();
    vi.useFakeTimers();
    try {
      await act(async () => {
        fireEvent.click(button);
      });
      expect(button).toHaveAccessibleName("Copied");
      expect(button).toHaveTextContent("✓");
      // Said aloud without a new line pushing the text down.
      expect(screen.getByTestId("copy-status")).toHaveClass("sr-only");
      await act(async () => {
        vi.advanceTimersByTime(2100);
      });
      expect(button).toHaveAccessibleName("Copy text");
    } finally {
      vi.useRealTimers();
    }
  });

  it("keeps a refusal of the clipboard in sight", async () => {
    writeText = vi.fn(async () => {
      throw new Error("denied");
    });
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
    await open();
    fireEvent.click(copy());
    await settle();
    expect(screen.getByTestId("copy-status")).not.toHaveClass("sr-only");
  });

  it("says what a summary gives and that a cloud service gets the text", async () => {
    await open({ ...settings, geminiApiKey: "made-up" });
    const button = screen.getByRole("button", { name: "Make a summary" });
    expect(button).not.toHaveClass("primary");
    expect(button).toHaveAccessibleDescription(/text does not change.*sends the text to Google/);
  });

  it("does not speak of sending when the summary is made on this computer", async () => {
    await open({
      ...settings,
      briefProvider: "openaiCompatible",
      briefBaseUrl: "http://127.0.0.1:11434/v1",
      briefOpenaiModel: "made-up",
    });
    const button = screen.getByRole("button", { name: "Make a summary" });
    expect(button).toHaveAccessibleDescription(/text does not change/);
    expect(button).not.toHaveAccessibleDescription(/sends/);
  });

  it("names the cloud service and offers to switch to this computer", async () => {
    stored = [done({ madeBy: "cloud", madeByHost: "api.openai.com" })];
    const toEngine = vi.fn();
    render(
      <QueuePanel
        settings={cloudSettings}
        readinessComplete={true}
        onOpenEngineSettings={toEngine}
      />,
    );
    await settle();
    const feed = screen.getByRole("complementary", { name: "Records" });
    fireEvent.click(within(feed).getByRole("button", { name: /first/ }));
    await settle();

    const line = screen.getByTestId("text-origin");
    expect(line).toHaveTextContent("OpenAI");
    expect(line).toHaveTextContent("chosen in the settings");
    fireEvent.click(within(line).getByRole("button", { name: "Switch to this computer" }));
    expect(toEngine).toHaveBeenCalled();
  });

  it("offers no switch when this computer already does the work", async () => {
    stored = [done({ madeBy: "cloud" })];
    await open(localSettings);
    expect(screen.queryByRole("button", { name: "Switch to this computer" })).toBeNull();
  });

  it.each([
    [localSettings, false],
    [cloudSettings, true],
  ])("puts first what brings a lost text back (cloud: %#)", async (panel, paid) => {
    reply = () => {
      throw "transcript-missing: gone";
    };
    await open(panel);

    const redo = screen.getByRole("button", { name: "Make it again" });
    expect(redo).toHaveClass("primary");
    expect(redo).toHaveAccessibleDescription(/takes time/);
    expect(/cost money/.test(document.body.textContent ?? "")).toBe(paid);
    expect(screen.getByRole("button", { name: "Check again" })).toHaveClass("text-link");
    expect(screen.getByText("File: first.txt")).toBeInTheDocument();
    expect(document.body).not.toHaveTextContent(PATH);
    // The file is gone, so the folder it was in is what can be shown.
    expect(screen.getByRole("button", { name: "Show in folder" })).toBeEnabled();
    expect(screen.queryByRole("button", { name: "Make a summary" })).toBeNull();
  });

  it("warns that subtitles of the video may be rough", async () => {
    stored = [
      done({ transcribe: { status: "done", attempts: 1, detail: "Saved (subs en): x" } }),
    ];
    await open();
    expect(screen.getByTestId("text-origin")).toHaveTextContent(
      "may have mistakes and no punctuation",
    );
  });

  it("says a short text needs no end mark", async () => {
    await open();
    expect(screen.queryByText("The whole text is shown")).toBeNull();
    expect(screen.queryByRole("button", { name: "Show more" })).toBeNull();
  });

  it("explains a path that is too long", async () => {
    reply = () => {
      throw "transcript-path-too-long: long";
    };
    await open();
    expect(screen.getByTestId("text-problem")).toHaveTextContent("path of this file is too long");
  });

  const RUSSIAN =
    "Всем привет! Сегодня покажу, как я снимаю неделю роликов за один вечер и не выгораю. " +
    "Это очень удобный способ, объясняю по шагам.";
  const UKRAINIAN =
    "Усім привіт! Сьогодні покажу, як я знімаю тиждень роликів за один вечір і не вигораю. " +
    "Це дуже зручний спосіб, пояснюю крок за кроком.";
  const ENGLISH =
    "Hello everyone! Today I will show how I film a week of reels in one evening and stay sane.";

  it.each([
    ["ru", UKRAINIAN, true],
    ["uk", RUSSIAN, true],
    ["ru", ENGLISH, true],
    ["en", RUSSIAN, true],
    ["ru", RUSSIAN, false],
    ["uk", UKRAINIAN, false],
    ["en", ENGLISH, false],
    [null, UKRAINIAN, false],
    ["ja", ENGLISH, false],
  ])("language %s: hint by the alphabet (%#)", async (language, words, hinted) => {
    stored = [done({ language })];
    reply = () => words;
    await open();
    expect(screen.queryByTestId("text-language") !== null).toBe(hinted);
    // Only a hint: nothing is blocked.
    expect(copy()).toBeEnabled();
  });
});

describe("how a text was made is stored on the record", () => {
  const saved = { kind: "done" as const, transcriptPath: PATH, summary: "Saved: x" };
  const options = { canDownloadUrls: true };

  async function transcribed(mode: Partial<typeof base>, extra: Partial<QueueItem> = {}) {
    const h = harness();
    await h.seed(row("a", "done", "pending", { artifact: artifact("a"), ...extra }));
    void h.queue.start({ ...settings, ...mode }, options);
    await tick();
    h.transcribe[0].resolve(saved);
    await tick();
    return h.item("a");
  }

  it.each([
    [{ transcriptionMode: "localWhisper" as const }, "local"],
    [{ transcriptionMode: "browserWhisper" as const }, "local"],
    [{ transcriptionMode: "httpApi" as const, apiBaseUrl: "https://api.openai.com/v1" }, "cloud"],
    [{ transcriptionMode: "httpApi" as const, apiBaseUrl: "http://127.0.0.1:8000/v1" }, "local"],
  ])("%o is %s", async (mode, madeBy) => {
    expect((await transcribed(mode)).madeBy).toBe(madeBy);
  });

  it("remembers which service heard the speech", async () => {
    const item = await transcribed({
      transcriptionMode: "httpApi",
      apiBaseUrl: "https://api.openai.com/v1",
    });
    expect(item.madeByHost).toBe("api.openai.com");
    const own = await transcribed({ transcriptionMode: "localWhisper" });
    expect(own.madeByHost).toBeUndefined();
  });

  it("is not claimed for a result found on disk", async () => {
    const item = await transcribed({ transcriptionMode: "localWhisper" }, { reused: true });
    expect(item.madeBy).toBeUndefined();
  });
});

describe("a text of three hours", () => {
  const sentence = "Это предложение из длинной записи, сказанное спокойным голосом. ";
  const long = Array.from({ length: 3200 }, (_, i) => `${i}. ${sentence}`).join("\n");

  it("keeps every word, in paragraphs a person can read", () => {
    expect(long.length).toBeGreaterThan(200_000);
    const parts = paragraphs(long);
    expect(Math.max(...parts.map((p) => p.length))).toBeLessThan(1200);
    expect(parts.join(" ")).toBe(long.replace(/\s+/g, " ").trim());
    // One line with no breaks at all is cut at the ends of sentences.
    expect(paragraphs(sentence.repeat(3000)).length).toBeGreaterThan(100);
  });

  it("shows the first page at once, the rest when asked, and copies at once", async () => {
    reply = () => long;
    render(<QueuePanel settings={settings} readinessComplete={true} />);
    await settle();
    const feed = screen.getByRole("complementary", { name: "Records" });

    const started = performance.now();
    fireEvent.click(within(feed).getByRole("button", { name: /first/ }));
    await vi.waitFor(() => expect(sheet().querySelector("p")).not.toBeNull(), { interval: 5 });
    const firstPage = performance.now() - started;
    const total = paragraphs(long).length;
    expect(sheet().querySelectorAll("p").length).toBeLessThan(total);
    expect(screen.queryByText("The whole text is shown")).toBeNull();
    for (let more; (more = screen.queryByRole("button", { name: "Show more" })); ) {
      fireEvent.click(more);
    }
    expect(sheet().querySelectorAll("p")).toHaveLength(total);
    expect(screen.getByText("The whole text is shown")).toBeInTheDocument();
    const whole = performance.now() - started;

    const asked = performance.now();
    fireEvent.click(copy());
    const copied = performance.now() - asked;

    expect(writeText).toHaveBeenCalledWith(long);
    console.log(
      `card 98: ${long.length} chars, first page ${firstPage.toFixed(0)} ms, ` +
        `whole ${whole.toFixed(0)} ms, copy ${copied.toFixed(1)} ms`,
    );
    // Thresholds of card 98 (jsdom, no layout).
    expect(firstPage).toBeLessThan(1000);
    expect(whole).toBeLessThan(5000);
    expect(copied).toBeLessThan(200);
  }, 20_000);
});
