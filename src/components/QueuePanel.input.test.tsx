/** Card 96: one way to put something in and get the text. */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { readFileSync } from "node:fs";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { defaultAppSettings, type AppSettings } from "../types/settings";
import { QueuePanel } from "./QueuePanel";

type DragPayload = { type: "enter" | "over" | "drop" | "leave"; paths?: string[] };
const drag = vi.hoisted(() => ({ handler: null as null | ((e: { payload: unknown }) => void) }));

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent: async (handler: (e: { payload: unknown }) => void) => {
      drag.handler = handler;
      return () => {};
    },
  }),
}));

const settings: AppSettings = {
  ...defaultAppSettings,
  outputDir: "C:\\Out",
  transcriptionMode: "localWhisper",
};

let invoked: Array<{ cmd: string; args: Record<string, unknown> }> = [];
let replies: Record<string, (args: Record<string, unknown>) => unknown> = {};

const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 30)));
const calls = (cmd: string) => invoked.filter((c) => c.cmd === cmd).map((c) => c.args);
const sources = () => calls("acquire_media_item").map((a) => a.source);
const rows = () => screen.queryAllByTestId("queue-row");
const getText = () => screen.getByTestId("start-queue");
const type = (value: string) => fireEvent.change(screen.getByTestId("url-input"), { target: { value } });
const press = async (el: Element) => {
  fireEvent.click(el);
  await settle();
};
const emit = async (payload: DragPayload) => {
  await act(async () => drag.handler!({ payload }));
  await settle();
};
const expanded = (files: string[], extra: Record<string, unknown> = {}) => () => ({
  files,
  emptyFolders: [],
  skippedNonMedia: [],
  errors: [],
  skippedInFolders: 0,
  ...extra,
});

beforeEach(() => {
  invoked = [];
  replies = {
    load_ui_queue_state: () => ({ items: [], disk: {} }),
    acquire_media_item: () => new Promise(() => {}),
  };
  mockWindows("main");
  mockIPC((cmd, args) => {
    const a = (args ?? {}) as Record<string, unknown>;
    invoked.push({ cmd, args: a });
    return replies[cmd]?.(a) ?? null;
  });
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

async function open(over: Partial<AppSettings> = {}, props: Record<string, unknown> = {}) {
  render(<QueuePanel settings={{ ...settings, ...over }} readinessComplete={true} {...props} />);
  await settle();
}

describe("one main way: Get text", () => {
  it("adds the typed link and starts it at once", async () => {
    await open();
    type("https://example.com/a");

    expect(getText()).toHaveTextContent("Get text");
    await press(getText());

    expect(rows()).toHaveLength(1);
    expect(sources()).toEqual(["https://example.com/a"]);
  });

  it("makes one record of a double press", async () => {
    await open();
    type("https://example.com/a");

    fireEvent.click(getText());
    fireEvent.click(getText());
    await settle();

    expect(rows()).toHaveLength(1);
    expect(sources()).toHaveLength(1);
  });

  it("adds a channel once when pressed again while it is still being read", async () => {
    let answer!: (channel: unknown) => void;
    replies.resolve_castbox_channel = () => new Promise((resolve) => (answer = resolve));
    await open();
    type("https://castbox.fm/channel/id1");

    // Nothing is added yet: only the guard of the panel stands between the presses.
    await press(getText());
    await press(getText());
    await press(screen.getByTestId("add-urls"));

    expect(calls("resolve_castbox_channel")).toHaveLength(1);
    answer({ cid: 1, title: "Show", episodes: [{ eid: 1, title: "One", url: "https://a.test/1.mp3" }] });
    await settle();

    expect(rows()).toHaveLength(1);
    expect(sources()).toEqual(["https://a.test/1.mp3"]);
  });

  it("asks and starts once when pressed again before the start", async () => {
    let answer!: (sends: unknown[]) => void;
    replies.pending_sends = () => new Promise((resolve) => (answer = resolve));
    await open();
    type("https://example.com/a");

    await press(getText());
    await press(getText());

    expect(calls("pending_sends")).toHaveLength(1);
    answer([]);
    await settle();
    expect(sources()).toHaveLength(1);
  });

  it("lists what was added, with Remove", async () => {
    await open();
    // One at a time: several files added at once are a job with its own screen (card 139).
    for (const path of ["D:\\a\\one.mp4", "D:\\a\\two.mp3"]) {
      replies["plugin:dialog|open"] = () => [path];
      await press(screen.getByRole("button", { name: "Choose files…" }));
    }

    const list = screen.getByRole("list", { name: "Added" });
    expect(within(list).getAllByRole("listitem")).toHaveLength(2);
    await press(within(list).getByRole("button", { name: "Remove two.mp3" }));

    expect(within(list).getAllByRole("listitem")).toHaveLength(1);
    await press(getText());
    expect(sources()).toEqual(["D:\\a\\one.mp4"]);
  });

  it("keeps Cyrillic, spaces and a leading dash of a file name", async () => {
    const path = "D:\\Мои видео\\-запись с созвона 1.mp4";
    replies["plugin:dialog|open"] = () => [path];
    await open();
    await press(screen.getByRole("button", { name: "Choose files…" }));
    await press(getText());

    expect(sources()).toEqual([path]);
  });
});

describe("a folder", () => {
  it("says how many other files were left out", async () => {
    replies["plugin:dialog|open"] = () => "D:\\Folder";
    replies.expand_media_paths = expanded(["D:\\Folder\\a.mp4"], { skippedInFolders: 4 });
    await open();
    await press(screen.getByRole("button", { name: "Choose folder…" }));

    expect(screen.getByTestId("skipped-notice")).toHaveTextContent(
      "Left out (not video or sound): 4",
    );
  });

  it("names the files that were left out when asked", async () => {
    replies["plugin:dialog|open"] = () => "D:\\Folder";
    replies.expand_media_paths = expanded(["D:\\Folder\\a.mp4"], {
      skippedInFolders: 3,
      skippedNames: ["notes.txt", "cover.psd"],
    });
    await open();
    await press(screen.getByRole("button", { name: "Choose folder…" }));

    const notice = screen.getByTestId("skipped-notice");
    expect(within(notice).getByText("Which files were left out?")).toBeInTheDocument();
    expect(notice).toHaveTextContent("notes.txt");
    expect(notice).toHaveTextContent("cover.psd");
    expect(notice).toHaveTextContent("and 1 more");
  });

  it("says that links to folders were not opened and that there were too many files", async () => {
    replies["plugin:dialog|open"] = () => "D:\\Folder";
    replies.expand_media_paths = expanded(["D:\\Folder\\a.mp4"], {
      skippedFolderLinks: 2,
      skippedTooDeep: 1,
      tooManyFiles: true,
    });
    await open();
    await press(screen.getByRole("button", { name: "Choose folder…" }));

    const notice = screen.getByTestId("skipped-notice");
    expect(notice).toHaveTextContent("Links to folders are not opened: 2.");
    expect(notice).toHaveTextContent("Folders nested too deep: 1.");
    expect(notice).toHaveTextContent("Too many files");
  });
});

describe("dragging over the window", () => {
  it("darkens the window and adds what is dropped", async () => {
    replies.expand_media_paths = expanded(["D:\\a\\one.mp4"]);
    await open();

    await emit({ type: "enter", paths: ["D:\\a\\one.mp4"] });
    expect(screen.getByTestId("drop-overlay")).toBeInTheDocument();
    await emit({ type: "drop", paths: ["D:\\a\\one.mp4"] });

    expect(screen.queryByTestId("drop-overlay")).toBeNull();
    expect(rows()).toHaveLength(1);
  });

  it("goes away when the drag leaves", async () => {
    await open();
    await emit({ type: "enter", paths: ["D:\\a\\one.mp4"] });
    await emit({ type: "leave" });
    expect(screen.queryByTestId("drop-overlay")).toBeNull();
  });

  it("keeps the opened result on the screen", async () => {
    replies.load_ui_queue_state = () => ({
      items: [
        {
          id: "old",
          kind: "url",
          source: "https://example.com/old",
          displayLabel: "Old talk",
          language: null,
          acquire: { status: "done", attempts: 1 },
          transcribe: { status: "done", attempts: 1 },
          transcriptPath: "C:\\Out\\old.txt",
        },
      ],
      disk: {},
    });
    replies.expand_media_paths = expanded(["D:\\a\\one.mp4"]);
    await open();
    await press(screen.getByRole("button", { name: /Old talk/ }));

    await emit({ type: "drop", paths: ["D:\\a\\one.mp4"] });

    expect(screen.getByTestId("record-title")).toHaveTextContent("Old talk");
    expect(rows()).toHaveLength(2);
    await press(screen.getByRole("button", { name: "Show what was added" }));
    expect(screen.getByRole("list", { name: "Added" })).toHaveTextContent("one.mp4");
  });
});

describe("links", () => {
  it("takes one video of a link with a playlist, unless the whole list is asked", async () => {
    await open();
    type("https://www.youtube.com/watch?v=abc&list=PL1");
    await press(getText());
    expect(sources()).toEqual(["https://www.youtube.com/watch?v=abc"]);
  });

  it("takes the whole playlist when asked", async () => {
    await open();
    type("https://www.youtube.com/watch?v=abc&list=PL1");
    fireEvent.click(screen.getByRole("checkbox", { name: "Take the whole playlist" }));
    await press(getText());
    expect(sources()).toEqual(["https://www.youtube.com/watch?v=abc&list=PL1"]);
  });

  it("names a line that is not a link and does not add it", async () => {
    await open();
    type("just words");
    expect(screen.getByTestId("link-problems")).toHaveTextContent("just words");
    await press(getText());
    expect(rows()).toHaveLength(0);
  });

  it("takes a link pasted anywhere in the window", async () => {
    await open();
    fireEvent.paste(document.body, {
      clipboardData: { getData: () => "https://example.com/pasted" },
    });
    expect(screen.getByTestId("url-input")).toHaveValue("https://example.com/pasted");
  });
});

describe("what goes where", () => {
  it("says that the sound goes to the service, by its human name", async () => {
    await open({
      transcriptionMode: "httpApi",
      apiBaseUrl: "https://generativelanguage.googleapis.com/v1beta/openai",
    });
    const line = screen.getByTestId("send-line");
    expect(within(line).getByText("Google").tagName).toBe("STRONG");
    expect(within(line).getByTitle("generativelanguage.googleapis.com")).toHaveTextContent(
      "generativelanguage.googleapis.com",
    );
  });

  it("keeps the whole address of an unknown service, port included", async () => {
    await open({ transcriptionMode: "httpApi", apiBaseUrl: "https://googleapis.com.evil.test:8443/v1" });
    const line = screen.getByTestId("send-line");
    expect(line).toHaveTextContent("googleapis.com.evil.test:8443");
    expect(line).not.toHaveTextContent("Google");
  });

  it("shows the real host with the name in the consent window", async () => {
    replies.pending_sends = () => [
      { kind: "recognition", host: "speech.googleapis.com:8443", local: false, parts: ["audio"] },
    ];
    await open();
    type("https://example.com/a");
    await press(getText());

    const dialog = screen.getByRole("dialog");
    expect(within(dialog).getByText("Google")).toBeInTheDocument();
    expect(within(dialog).getByTitle("speech.googleapis.com:8443")).toHaveTextContent(
      "speech.googleapis.com:8443",
    );
  });

  it("says that recognition on this computer sends nothing", async () => {
    await open();
    expect(screen.getByTestId("send-line")).toHaveTextContent("on this computer");
  });
});

describe("summaries", () => {
  it("is chosen by an explicit switch and kept on the record", async () => {
    await open();
    await press(screen.getByRole("radio", { name: "Summary" }));
    type("https://example.com/a");
    await press(screen.getByTestId("add-urls"));
    await settle();
    await act(() => new Promise<void>((r) => setTimeout(r, 500)));

    const saved = calls("save_ui_queue").slice(-1)[0];
    expect(JSON.stringify(saved)).toContain('"scenario":"summary"');
  });

  it("is made from a finished transcript file", async () => {
    replies["plugin:dialog|open"] = () => "D:\\Мои тексты\\-call.srt";
    replies.run_brief_for_item = () => "C:\\Out\\call.brief.pdf";
    await open({ geminiApiKey: "key" });
    await press(screen.getByRole("radio", { name: "Summary" }));

    await press(screen.getByRole("button", { name: "From ready text or subtitles…" }));

    expect(calls("run_brief_for_item")[0]).toMatchObject({
      transcriptPath: "D:\\Мои тексты\\-call.srt",
      videoPath: null,
    });
    expect(screen.getByTestId("file-summary")).toHaveTextContent("C:\\Out\\call.brief.pdf");
  });

  it("calls the main button Make summary, and the second one Only add", async () => {
    await open({ geminiApiKey: "key" });
    await press(screen.getByRole("radio", { name: "Summary" }));
    type("https://example.com/a");

    expect(getText()).toHaveTextContent("Make summary");
    expect(screen.getByTestId("add-urls")).toHaveTextContent("Only add");
  });

  it("sends nothing from Make summary until the consent is given", async () => {
    replies.pending_sends = () => [
      { kind: "summary", host: "generativelanguage.googleapis.com", local: false, parts: ["text"] },
    ];
    await open({ geminiApiKey: "key" });
    await press(screen.getByRole("radio", { name: "Summary" }));
    type("https://example.com/a");
    await press(getText());

    const dialog = screen.getByRole("dialog");
    expect(calls("pending_sends")[0]).toMatchObject({ summary: true });
    const sent = () =>
      ["acquire_media_item", "run_brief_for_item", "grant_send_consent"].flatMap(calls);
    expect(sent()).toEqual([]);

    await press(within(dialog).getByRole("button", { name: "Don't send" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(sent()).toEqual([]);
  });
});

describe("not ready", () => {
  it("shows the reason and a button instead of a pale button", async () => {
    const onFix = vi.fn();
    await open({}, { readinessComplete: false, blocker: "ffmpeg", onFix });

    expect(screen.queryByTestId("start-queue")).toBeNull();
    expect(screen.getByTestId("not-ready")).toHaveTextContent("component");
    const install = within(screen.getByTestId("not-ready")).getByRole("button", { name: "Install" });
    expect(install).toHaveClass("primary");
    // Above the form: the one thing to do is in sight without scrolling.
    expect(
      screen.getByTestId("not-ready").compareDocumentPosition(screen.getByTestId("url-input")),
    ).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
    await press(install);
    expect(onFix).toHaveBeenCalledWith("ffmpeg");
  });

  it("gives the reason of a failed download in plain words", async () => {
    replies.load_ui_queue_state = () => ({
      items: [
        {
          id: "failed",
          kind: "url",
          source: "https://example.com/x",
          displayLabel: "Clip",
          language: null,
          acquire: { status: "error", attempts: 1, detail: "HTTP Error 403: Forbidden" },
          transcribe: { status: "pending", attempts: 0 },
        },
      ],
      disk: {},
    });
    await open();
    await press(screen.getByRole("button", { name: /Clip/ }));

    expect(screen.getByTestId("record-problem")).toHaveTextContent("The site refused to give the file");
  });
});

describe("words of the interface", () => {
  it.each(["en", "ru", "uk"])("has no batch or items in %s", (lang) => {
    const bad = /batch|\bitems?\b|пакет|элемент|елемент/i;
    for (const file of ["queue", "shell", "readiness", "common"]) {
      const values: string[] = [];
      JSON.parse(readFileSync(`src/locales/${lang}/${file}.json`, "utf8"), (_key, value) => {
        if (typeof value === "string") values.push(value);
        return value;
      });
      // `{{count}}`-style names are not words a person reads.
      const words = values.map((v) => v.replace(/\{\{.*?\}\}/g, ""));
      expect(words.filter((v) => bad.test(v)), file).toEqual([]);
    }
  });
});
