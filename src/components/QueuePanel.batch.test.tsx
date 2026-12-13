/** Card 138: a start of several records is visible, says what leaves and asks first. */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import i18n from "../i18n";
import { openRecord } from "../test/records";
import type { QueueItem } from "../types/queue";
import { type AppSettings, defaultAppSettings } from "../types/settings";
import { QueuePanel } from "./QueuePanel";

const local: AppSettings = {
  ...defaultAppSettings,
  outputDir: "C:\\Out",
  transcriptionMode: "localWhisper",
  acquireConcurrency: 8,
  maxPendingArtifacts: 100,
};
const cloud: AppSettings = {
  ...local,
  transcriptionMode: "httpApi",
  apiBaseUrl: "https://api.example.com/v1",
};
/** Speech is recognised here; only the summary goes out. */
const summaryOut: AppSettings = { ...local, geminiApiKey: "key", briefProvider: "gemini" };

const record = (id: string, over: Partial<QueueItem> = {}): QueueItem => ({
  id,
  kind: "file",
  source: `D:\\media\\${id}.mp4`,
  displayLabel: id,
  language: null,
  scenario: "text",
  acquire: { status: "pending", attempts: 0 },
  transcribe: { status: "pending", attempts: 0 },
  ...over,
});
const finished = (id: string) =>
  record(id, {
    acquire: { status: "done", attempts: 1 },
    transcribe: { status: "done", attempts: 1 },
    transcriptPath: `C:\\Out\\${id}.txt`,
  });

let stored: QueueItem[] = [];
let invoked: Array<{ cmd: string; args: Record<string, unknown> }> = [];

const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 30)));
const calls = (cmd: string) => invoked.filter((c) => c.cmd === cmd).map((c) => c.args);
const started = () => calls("acquire_media_item").map((a) => a.source);
const startButton = () => screen.getByTestId("start-queue");
const click = async (el: Element) => {
  fireEvent.click(el);
  await settle();
};
const press = (name: string | RegExp) => click(screen.getByRole("button", { name }));
const dialog = () => screen.queryByRole("dialog");
const answer = (name: string | RegExp) => click(within(dialog()!).getByRole("button", { name }));
const type = (value: string) => fireEvent.change(screen.getByTestId("url-input"), { target: { value } });

beforeEach(() => {
  invoked = [];
  stored = [record("one"), record("two"), record("three")];
  localStorage.clear();
  mockWindows("main");
  mockIPC((cmd, args) => {
    invoked.push({ cmd, args: (args ?? {}) as Record<string, unknown> });
    if (cmd === "load_ui_queue_state") return { items: stored, disk: {} };
    if (cmd === "acquire_media_item") return new Promise(() => {});
    if (cmd === "pending_sends") return [];
    return null;
  });
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  await i18n.changeLanguage("en");
});

async function open(settings: AppSettings = local, props: Record<string, unknown> = {}) {
  const view = render(<QueuePanel settings={settings} readinessComplete={true} {...props} />);
  await settle();
  return view;
}

describe("1: the button says how many records it takes", () => {
  it("counts on the add screen and on the record screen", async () => {
    await open();
    expect(startButton()).toHaveTextContent("Get texts: 3 records");
    openRecord("two");
    expect(startButton()).toHaveTextContent("Get texts: 3 records");
  });

  it("counts what the run takes: links of the field, not finished records", async () => {
    stored = [record("one"), record("two"), finished("old")];
    await open();
    type("https://example.com/a");
    expect(startButton()).toHaveTextContent("Get texts: 3 records");

    await click(startButton());

    expect(started()).toHaveLength(3);
  });

  it("does not count links that nothing can download", async () => {
    stored = [
      record("one"),
      record("two"),
      record("link", { kind: "url", source: "https://example.com/x" }),
    ];
    await open(local, { ytDlpAvailable: false });
    expect(startButton()).toHaveTextContent("Get texts: 2 records");
    await click(startButton());
    expect(started()).toHaveLength(2);
  });

  it("names the summaries when the run makes them", async () => {
    stored = [record("one", { scenario: "summary" }), record("two", { scenario: "summary" })];
    await open({ ...summaryOut, generateBrief: true });
    expect(startButton()).toHaveTextContent("Texts and summaries: 2 records");
  });

  it("keeps the label of one record", async () => {
    stored = [record("one")];
    await open();
    expect(startButton()).toHaveTextContent(/^Get text$/);
  });

  it.each([
    ["ru", "Получить тексты: 123 записи", "Тексты и итоги: 123 записи", "Получить тексты: 5 записей"],
    ["uk", "Отримати тексти: 123 записи", "Тексти й підсумки: 123 записи", "Отримати тексти: 5 записів"],
    ["en", "Get texts: 123 records", "Texts and summaries: 123 records", "Get texts: 5 records"],
  ])("has the plural forms of %s", async (lang, texts, summaries, five) => {
    await i18n.changeLanguage(lang);
    const t = i18n.getFixedT(lang, "shell");
    expect(t("batch.texts", { count: 123 })).toBe(texts);
    expect(t("batch.summaries", { count: 123 })).toBe(summaries);
    expect(t("batch.texts", { count: 5 })).toBe(five);
  });
});

describe("2: what leaves the computer stands above the button of the record screen", () => {
  it("says it for all records the button takes", async () => {
    stored = [record("one"), record("scan", { source: "D:\\media\\scan.pdf" })];
    await open({ ...cloud, visionMode: "gemini" });
    openRecord("one");

    const bar = startButton().parentElement!;
    const line = within(bar).getByTestId("send-line");
    expect(line).toHaveTextContent("api.example.com");
    // The other record is a scan: its pages go out too.
    expect(line).toHaveTextContent("Google");
    expect(line.nextElementSibling).toBe(startButton());
  });
});

describe("3: a start of several records asks first", () => {
  it("asks even with the consent given, and Cancel starts nothing", async () => {
    await open(cloud);
    await click(startButton());

    expect(dialog()).toHaveTextContent("3 records");
    expect(dialog()).toHaveTextContent("api.example.com");
    expect(within(dialog()!).queryByRole("button", { name: /Texts only/ })).toBeNull();
    expect(started()).toEqual([]);

    await answer("Cancel");

    expect(dialog()).toBeNull();
    expect(started()).toEqual([]);
    expect(calls("pending_sends")).toEqual([]);
    expect(calls("grant_send_consent")).toEqual([]);
  });

  it("starts exactly the named records on Send", async () => {
    await open(cloud);
    openRecord("two");
    await click(startButton());
    await answer("Send 3");

    expect(started()).toHaveLength(3);
  });

  it("offers texts only when summaries are all that is sent, and then sends no summary", async () => {
    stored = [record("one", { scenario: "summary" }), record("two", { scenario: "summary" })];
    await open({ ...summaryOut, generateBrief: true });
    await click(startButton());
    await answer("Texts only, summaries later");
    await act(() => new Promise<void>((r) => setTimeout(r, 500)));

    expect(started()).toHaveLength(2);
    expect(calls("pending_sends")[0]).toMatchObject({ summary: false });
    const saved = JSON.stringify(calls("save_ui_queue").slice(-1)[0]);
    expect(saved).not.toContain('"scenario":"summary"');
    expect(calls("acquire_media_item").map((a) => (a.settings as AppSettings).generateBrief)).toEqual(
      [false, false],
    );
  });

  it("does not ask about one record", async () => {
    stored = [record("one")];
    await open(cloud);
    await click(startButton());
    expect(dialog()).toBeNull();
    expect(started()).toHaveLength(1);
  });

  it("does not ask when nothing is sent", async () => {
    await open(local);
    await click(startButton());
    expect(dialog()).toBeNull();
    expect(started()).toHaveLength(3);
  });

  it("does not ask about sound when the records are pictures read here", async () => {
    stored = [
      record("a", { source: "D:\\media\\a.png" }),
      record("b", { source: "D:\\media\\b.docx" }),
    ];
    await open({ ...cloud, visionMode: "disabled" });
    await click(startButton());
    expect(dialog()).toBeNull();
  });

  it("asks again before the summaries refused during the run are sent together", async () => {
    stored = [record("one", { scenario: "summary" }), record("two", { scenario: "summary" })];
    mockIPC((cmd, args) => {
      invoked.push({ cmd, args: (args ?? {}) as Record<string, unknown> });
      if (cmd === "load_ui_queue_state") return { items: stored, disk: {} };
      if (cmd === "pending_sends") return [];
      // Text is ready at once; the summary service is no longer the one agreed to.
      if (cmd === "acquire_media_item") {
        return { kind: "completed", transcriptPath: "C:\\Out\\t.txt", summary: "" };
      }
      if (cmd === "run_brief_for_item") throw "consent-required: nothing was sent";
      return null;
    });
    await open({ ...summaryOut, generateBrief: true });
    await click(startButton());
    await answer("Send 2");
    await act(() => new Promise<void>((r) => setTimeout(r, 200)));

    expect(calls("run_brief_for_item")).toHaveLength(2);
    expect(dialog()).toHaveTextContent("2 records");
    expect(dialog()).toHaveTextContent("Google");

    await answer("Cancel");
    expect(calls("run_brief_for_item")).toHaveLength(2);
  });

  it("asks on a start from outside the button", async () => {
    await open(cloud, { startRequest: 1 });
    expect(dialog()).toHaveTextContent("3 records");
    expect(started()).toEqual([]);
  });
});

describe("4: no long-path prefix where a person reads", () => {
  const long = "\\\\?\\D:\\media\\talk.mp4";

  it("shows the file name, the plain path in the tooltip, and keeps the source", async () => {
    stored = [record("talk", { source: long })];
    await open();

    const added = screen.getByRole("list", { name: "Added" });
    expect(within(added).getByTitle("D:\\media\\talk.mp4")).toHaveTextContent("talk.mp4");

    openRecord("talk");
    const source = screen.getByTestId("record-source");
    expect(source).toHaveTextContent("talk.mp4");
    expect(source.textContent).not.toContain("D:\\");
    expect(within(source).getByTitle("D:\\media\\talk.mp4")).toBeInTheDocument();
    expect(document.body.innerHTML).not.toContain("\\\\?\\");

    await click(startButton());
    expect(started()).toEqual([long]);
  });

  it("reads a network path as a network path", async () => {
    stored = [record("talk", { source: "\\\\?\\UNC\\server\\share\\talk.mp4" })];
    await open();
    openRecord("talk");
    const source = screen.getByTestId("record-source");
    expect(within(source).getByTitle("\\\\server\\share\\talk.mp4")).toBeInTheDocument();
    expect(document.body.innerHTML).not.toContain("UNC");
  });

  it("shows a link as before", async () => {
    stored = [record("link", { kind: "url", source: "https://example.com/talk" })];
    await open();
    openRecord("link");
    expect(screen.getByTestId("record-source")).toHaveTextContent("https://example.com/talk");
  });

  it("cleans the path of a saved text too", async () => {
    stored = [{ ...finished("talk"), transcriptPath: "\\\\?\\C:\\Out\\talk.txt" }];
    await open();
    openRecord("talk");
    expect(document.body.innerHTML).not.toContain("\\\\?\\");
  });
});

describe("5: one language for all records that wait", () => {
  const select = () => screen.getByRole("combobox", { name: /talk-a/ });

  it("is offered when others differ and sets it for all", async () => {
    stored = [record("talk-a", { language: "de" }), record("talk-b"), finished("old")];
    await open();
    openRecord("talk-a");

    await press("Use this language for all 2 records");

    expect(screen.queryByRole("button", { name: /Use this language/ })).toBeNull();
    await click(startButton());
    expect(calls("acquire_media_item").map((a) => (a.settings as AppSettings).language)).toEqual([
      "de",
      "de",
    ]);
  });

  it("is not offered when they agree", async () => {
    stored = [record("talk-a", { language: "de" }), record("talk-b", { language: "de" })];
    await open();
    openRecord("talk-a");
    expect(select()).toHaveValue("de");
    expect(screen.queryByRole("button", { name: /Use this language/ })).toBeNull();
  });
});

describe("6: the chosen language does not fit the file names", () => {
  const russian = (id: string, language: string | null) =>
    record(id, { language, displayLabel: `Встреча ${id}` });

  it("warns on both screens and switches them all to detection", async () => {
    stored = [russian("a", "en"), russian("b", "en"), record("c", { language: "en" })];
    await open();
    expect(screen.getByTestId("language-mismatch")).toHaveTextContent("English");
    openRecord("Встреча a");
    const warning = within(startButton().parentElement!).getByTestId("language-mismatch");

    await click(within(warning).getByRole("button", { name: "Detect language automatically" }));

    expect(screen.queryByTestId("language-mismatch")).toBeNull();
    await click(startButton());
    expect(calls("acquire_media_item").map((a) => (a.settings as AppSettings).language)).toEqual([
      null,
      null,
      null,
    ]);
  });

  it.each([null, "ru", "uk"])("says nothing for %s", async (language) => {
    stored = [russian("a", language), russian("b", language)];
    await open();
    expect(screen.queryByTestId("language-mismatch")).toBeNull();
  });

  it("says nothing when the names are mostly not Cyrillic", async () => {
    stored = [russian("a", "en"), record("b", { language: "en" }), record("c", { language: "en" })];
    await open();
    expect(screen.queryByTestId("language-mismatch")).toBeNull();
  });
});

describe("7: a new add starts with detection", () => {
  it("does not carry over the language chosen in an earlier session", async () => {
    stored = [];
    const first = await open();
    fireEvent.change(screen.getByTestId("batch-language-select"), { target: { value: "en" } });
    first.unmount();

    await open();
    expect(screen.getByTestId("batch-language-select")).toHaveValue("");
    type("https://example.com/a");
    await click(startButton());
    expect(calls("acquire_media_item").map((a) => (a.settings as AppSettings).language)).toEqual([
      null,
    ]);
  });
});
