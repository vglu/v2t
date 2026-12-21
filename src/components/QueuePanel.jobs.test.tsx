/** Card 139: one added thing is one job. */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import i18n from "../i18n";
import type { QueueItem } from "../types/queue";
import { type AppSettings, defaultAppSettings } from "../types/settings";
import { QueuePanel } from "./QueuePanel";

const drag = vi.hoisted(() => ({ handler: null as null | ((e: { payload: unknown }) => void) }));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent: async (handler: (e: { payload: unknown }) => void) => {
      drag.handler = handler;
      return () => {};
    },
  }),
}));

const local: AppSettings = {
  ...defaultAppSettings,
  outputDir: "C:\\Out",
  transcriptionMode: "localWhisper",
  acquireConcurrency: 8,
  maxPendingArtifacts: 100,
};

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
const done: Partial<QueueItem> = {
  acquire: { status: "done", attempts: 1 },
  transcribe: { status: "done", attempts: 1 },
};
const failed: Partial<QueueItem> = { acquire: { status: "error", attempts: 1, detail: "disk" } };
const member = (id: string, over: Partial<QueueItem> = {}) =>
  record(id, { groupId: "g1", groupTitle: "Stars", ...over });

type Reply = (args: Record<string, unknown>) => unknown;
let stored: QueueItem[] = [];
let invoked: Array<{ cmd: string; args: Record<string, unknown> }> = [];
let replies: Record<string, Reply> = {};

const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 30)));
const saveWait = () => act(() => new Promise<void>((r) => setTimeout(r, 500)));
const calls = (cmd: string) => invoked.filter((c) => c.cmd === cmd).map((c) => c.args);
const click = async (el: Element) => {
  fireEvent.click(el);
  await settle();
};
const press = (name: string | RegExp) => click(screen.getByRole("button", { name }));
const rows = () => screen.queryAllByTestId("queue-row");
const jobScreen = () => screen.queryByTestId("job-screen");
const files = (paths: string[]) => ({
  files: paths,
  skippedNonMedia: [],
  emptyFolders: [],
  errors: [],
});
const names = (folder: string, count: number) =>
  Array.from({ length: count }, (_, i) => `${folder}\\part ${i + 1}.mp4`);

beforeEach(() => {
  invoked = [];
  stored = [];
  replies = {};
  localStorage.clear();
  mockWindows("main");
  mockIPC((cmd, args) => {
    const a = (args ?? {}) as Record<string, unknown>;
    invoked.push({ cmd, args: a });
    if (cmd in replies) return replies[cmd](a);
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

async function open(settings: AppSettings = local) {
  const view = render(<QueuePanel settings={settings} readinessComplete={true} />);
  await settle();
  return view;
}

/** The folder dialog answers `dir`, the expansion of it `paths`. */
async function addFolder(dir: string, paths: string[]) {
  replies["plugin:dialog|open"] = () => dir;
  replies.expand_media_paths = () => files(paths);
  await press("Choose folder…");
}

async function addFiles(paths: string[]) {
  replies["plugin:dialog|open"] = () => paths;
  await press("Choose files…");
}

describe("A1: a job of several records is one row", () => {
  it("shows a folder as one row with its name, count and state", async () => {
    await open();
    await addFolder("D:\\media\\Stars", names("D:\\media\\Stars", 3));

    expect(rows()).toHaveLength(1);
    expect(rows()[0]).toHaveTextContent("Stars");
    expect(rows()[0]).toHaveTextContent("3 records");
    expect(rows()[0]).toHaveTextContent("not started");
  });

  it("names several files by their number; one file stays a record", async () => {
    await open();
    await addFiles(["D:\\media\\a.mp4", "D:\\media\\b.mp4"]);
    expect(rows()).toHaveLength(1);
    expect(rows()[0]).toHaveTextContent("2 files");

    await click(screen.getAllByRole("button", { name: "New record" })[0]);
    await addFiles(["D:\\media\\c.mp4"]);
    expect(rows()).toHaveLength(2);
    expect(rows()[1]).toHaveTextContent("c");
    expect(rows()[1]).not.toHaveTextContent("records");
  });

  it("tells how many are done and how many failed", async () => {
    stored = [member("a", done), member("b", failed), member("c"), record("alone")];
    await open();

    expect(rows()).toHaveLength(2);
    expect(rows()[0]).toHaveTextContent("1 of 3 done");
    expect(rows()[0]).toHaveTextContent("1 failed");
  });

  it("opens a saved queue without job fields as before", async () => {
    stored = [record("a"), record("b"), record("c")];
    await open();
    expect(rows()).toHaveLength(3);
    expect(jobScreen()).toBeNull();
  });

  it("reads a playlist record as a job", async () => {
    const video = (index: number, status: "done" | "pending") => ({
      id: `s${index}`,
      index,
      title: `video ${index}`,
      originalUrl: `https://example.com/${index}`,
      status,
    });
    stored = [
      record("list", {
        kind: "url",
        source: "https://example.com/list",
        playlistTitle: "Evening talks",
        subtasks: [video(1, "done"), video(2, "pending")],
      }),
    ];
    await open();
    expect(rows()[0]).toHaveTextContent("Evening talks");
    expect(rows()[0]).toHaveTextContent("1 of 2 done");
  });

  it("keeps the job after the program is opened again", async () => {
    const first = await open();
    await addFolder("D:\\media\\Stars", names("D:\\media\\Stars", 2));
    await saveWait();
    stored = calls("save_ui_queue").slice(-1)[0].items as QueueItem[];
    expect(stored.map((it) => it.groupTitle)).toEqual(["Stars", "Stars"]);
    expect(stored[0].groupId).toBe(stored[1].groupId);
    first.unmount();

    await open();
    expect(rows()).toHaveLength(1);
    expect(rows()[0]).toHaveTextContent("Stars");
  });

  it("makes one job of the channel a link names", async () => {
    replies.resolve_castbox_channel = () => ({
      title: "Night radio",
      episodes: [
        { url: "https://castbox.fm/episode/1", title: "one" },
        { url: "https://castbox.fm/episode/2", title: "two" },
      ],
    });
    await open();
    fireEvent.change(screen.getByTestId("url-input"), {
      target: { value: "https://castbox.fm/channel/id1\nhttps://example.com/x" },
    });
    await click(screen.getByTestId("add-urls"));

    expect(rows()).toHaveLength(2);
    expect(rows()[0]).toHaveTextContent("Night radio");
    expect(rows()[0]).toHaveTextContent("2 records");
  });
});

describe("A2: adding a folder or several files opens the job screen", () => {
  it("opens it and starts nothing", async () => {
    await open();
    await addFolder("D:\\media\\Stars", names("D:\\media\\Stars", 3));

    expect(within(jobScreen()!).getByRole("heading", { name: "Stars" })).toBeInTheDocument();
    expect(within(jobScreen()!).getByRole("button", { name: "part 2" })).toBeInTheDocument();
    expect(calls("acquire_media_item")).toEqual([]);
  });

  it("opens it for a drop, also over an open record", async () => {
    stored = [record("alone")];
    await open();
    await click(rows()[0].querySelector(".feed-item")!);
    replies.expand_media_paths = () => files(names("D:\\media\\Stars", 2));

    await act(async () =>
      drag.handler!({ payload: { type: "drop", paths: ["D:\\media\\Stars"] } }),
    );
    await settle();

    expect(within(jobScreen()!).getByRole("heading", { name: "Stars" })).toBeInTheDocument();
  });

  it("says what a folder left out on the job screen", async () => {
    await open();
    replies["plugin:dialog|open"] = () => "D:\\media\\Stars";
    replies.expand_media_paths = () => ({
      ...files(names("D:\\media\\Stars", 2)),
      skippedInFolders: 4,
    });
    await press("Choose folder…");

    expect(within(jobScreen()!).getByTestId("skipped-notice")).toBeInTheDocument();
  });
});

const cloud: AppSettings = {
  ...local,
  transcriptionMode: "httpApi",
  apiBaseUrl: "https://api.example.com/v1",
};
/** Speech is recognised here; only the summary goes out. */
const summaryOut: AppSettings = { ...local, geminiApiKey: "key", briefProvider: "gemini" };

const onJob = () => within(jobScreen()!);
const jobStart = () => screen.getByTestId("job-start");
const dialog = () => screen.queryByRole("dialog");
const answer = (name: string | RegExp) => click(within(dialog()!).getByRole("button", { name }));
const tick = (name: string) => click(onJob().getByRole("checkbox", { name: `Take ${name}` }));
const started = () => calls("acquire_media_item").map((a) => a.source);
const media = (id: string) => `D:\\media\\${id}.mp4`;
const openFeed = (text: string) =>
  click(rows().find((r) => r.textContent?.includes(text))!.querySelector(".feed-item")!);
const tableRows = () => onJob().getAllByRole("row").slice(1);

/** Two jobs and a record of its own. */
const twoJobs = () => [
  member("a"),
  member("b"),
  member("c"),
  member("x", { groupId: "g2", groupTitle: "Moon" }),
  member("y", { groupId: "g2", groupTitle: "Moon" }),
  record("alone"),
];

describe("B3: what will be done stands above the files", () => {
  it("has the choice, the language, what leaves and the button with the count", async () => {
    stored = twoJobs();
    await open(cloud);
    await openFeed("Stars");

    expect(onJob().getByRole("radio", { name: "Text only" })).toBeChecked();
    expect(onJob().getByRole("radio", { name: "Text and summaries" })).not.toBeChecked();
    expect(onJob().getByRole("combobox", { name: "Speech language" })).toHaveValue("");
    expect(onJob().getByTestId("send-line")).toHaveTextContent("api.example.com");
    expect(jobStart()).toHaveTextContent("Get texts: 3 records");
    const table = onJob().getByRole("table");
    expect(jobStart().compareDocumentPosition(table)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
  });

  it("asks before sending more than one record, and Cancel starts nothing", async () => {
    stored = twoJobs();
    await open(cloud);
    await openFeed("Stars");
    await click(jobStart());

    expect(dialog()).toHaveTextContent("3 records");
    await answer("Cancel");
    expect(started()).toEqual([]);
  });

  it("gives one language to the files of the job and to no others", async () => {
    stored = twoJobs();
    await open();
    await openFeed("Stars");
    fireEvent.change(onJob().getByRole("combobox", { name: "Speech language" }), {
      target: { value: "de" },
    });
    await click(jobStart());

    const languages = calls("acquire_media_item").map((a) => (a.settings as AppSettings).language);
    expect(languages).toEqual(["de", "de", "de"]);
    await saveWait();
    const saved = calls("save_ui_queue").slice(-1)[0].items as QueueItem[];
    expect(saved.filter((it) => it.language === "de").map((it) => it.id)).toEqual(["a", "b", "c"]);
  });

  it("starts a new job as text even with summaries switched on in the settings", async () => {
    await open({ ...summaryOut, generateBrief: true });
    await addFolder("D:\\media\\Stars", names("D:\\media\\Stars", 2));
    expect(onJob().getByRole("radio", { name: "Text only" })).toBeChecked();
    expect(jobStart()).toHaveTextContent("Get texts: 2 records");
  });

  it("starts it with summaries when that was pressed on the add screen", async () => {
    await open(summaryOut);
    await click(screen.getByRole("radio", { name: "Summary" }));
    await addFolder("D:\\media\\Stars", names("D:\\media\\Stars", 2));
    expect(jobStart()).toHaveTextContent("Texts and summaries: 2 records");
  });

  it("keeps the summaries asked for while no service is set up", async () => {
    stored = twoJobs();
    await open();
    await openFeed("Moon");
    await click(onJob().getByRole("radio", { name: "Text and summaries" }));
    expect(onJob().getByTestId("not-ready")).toBeInTheDocument();
    await click(jobStart());

    expect(started()).toHaveLength(2);
    await saveWait();
    const saved = calls("save_ui_queue").slice(-1)[0].items as QueueItem[];
    expect(saved.filter((it) => it.scenario === "summary").map((it) => it.id)).toEqual(["x", "y"]);
  });
});

describe("B4: the start takes exactly the ticked files of this job", () => {
  it("changes the count by unticking and starts only what is ticked", async () => {
    stored = twoJobs();
    await open();
    await openFeed("Stars");
    await tick("b");
    expect(jobStart()).toHaveTextContent("Get texts: 2 records");

    await click(jobStart());

    expect(started()).toEqual([media("a"), media("c")]);
  });

  it("can untick and tick all", async () => {
    stored = twoJobs();
    await open();
    await openFeed("Stars");
    await click(onJob().getByRole("checkbox", { name: "Take all shown files" }));
    expect(jobStart()).toBeDisabled();
    await click(onJob().getByRole("checkbox", { name: "Take all shown files" }));
    expect(jobStart()).toHaveTextContent("Get texts: 3 records");
  });

  it("offers no tick for a finished file and does not take it", async () => {
    stored = [member("a", done), member("b"), member("c")];
    await open();
    await openFeed("Stars");
    expect(onJob().getByRole("checkbox", { name: "Take a" })).toBeDisabled();
    expect(jobStart()).toHaveTextContent("Get texts: 2 records");
    await click(jobStart());
    expect(started()).toEqual([media("b"), media("c")]);
  });

  it("takes stopped files again", async () => {
    stored = [
      member("a", { acquire: { status: "cancelled", attempts: 1 } }),
      member("b"),
    ];
    await open();
    await openFeed("Stars");
    expect(jobStart()).toHaveTextContent("Get texts: 2 records");
    await click(jobStart());
    expect(started()).toEqual([media("a"), media("b")]);
  });

  it("adds nothing that was ticked while the question was open", async () => {
    stored = twoJobs();
    await open(cloud);
    await openFeed("Stars");
    await tick("c");
    await click(jobStart());
    await tick("c");
    await answer("Send 2");
    expect(started()).toEqual([media("a"), media("b")]);
  });

  it("leaves the files of jobs out of the start of the add screen", async () => {
    stored = twoJobs();
    await open();
    const add = screen.getByRole("list", { name: "Added" });
    expect(within(add).getAllByRole("listitem")).toHaveLength(1);
    expect(screen.getByTestId("start-queue")).toHaveTextContent(/^Get text$/);
    await click(screen.getByTestId("start-queue"));
    expect(started()).toEqual([media("alone")]);
  });

  it("takes only the record itself from the screen of one of them, ticked or not", async () => {
    stored = twoJobs();
    await open();
    await openFeed("Stars");
    await tick("b");
    await click(onJob().getByRole("button", { name: "b" }));
    expect(screen.getByTestId("start-queue")).toHaveTextContent(/^Get text$/);
    await click(screen.getByTestId("start-queue"));
    expect(started()).toEqual([media("b")]);
  });

  it("starts the episodes of a channel typed together with a link of its own", async () => {
    replies.resolve_castbox_channel = () => ({
      title: "Night radio",
      episodes: [
        { url: "https://castbox.fm/episode/1", title: "one" },
        { url: "https://castbox.fm/episode/2", title: "two" },
      ],
    });
    stored = twoJobs();
    await open();
    fireEvent.change(screen.getByTestId("url-input"), {
      target: { value: "https://castbox.fm/channel/id1\nhttps://example.com/x" },
    });
    await click(screen.getByTestId("start-queue"));

    expect([...started()].sort()).toEqual(
      [
        media("alone"),
        "https://castbox.fm/episode/1",
        "https://castbox.fm/episode/2",
        "https://example.com/x",
      ].sort(),
    );
  });
});

describe("B5: filtering only in the column headers", () => {
  const filterBy = async (column: "Name" | "State", value: string) => {
    await click(onJob().getByRole("button", { name: `${column}: filter` }));
    const field = onJob().getByLabelText(`Column “${column}”: ${column === "Name" ? "contains" : "equals"}`);
    fireEvent.change(field, { target: { value } });
    await click(onJob().getByRole("button", { name: "Apply" }));
  };

  it("filters the names that contain and the states that equal", async () => {
    stored = [member("moon", done), member("Moonrise"), member("sun", failed)];
    await open();
    await openFeed("Stars");
    expect(onJob().queryByRole("textbox")).toBeNull();
    expect(onJob().queryByRole("searchbox")).toBeNull();

    await filterBy("Name", "moon");
    expect(tableRows()).toHaveLength(2);
    await filterBy("State", "done");
    expect(tableRows()).toHaveLength(1);
    // What is hidden stays ticked and is still counted.
    expect(jobStart()).toHaveTextContent("Get text");

    await click(onJob().getByRole("button", { name: "Name: filter" }));
    await click(onJob().getByRole("button", { name: "Reset" }));
    await click(onJob().getByRole("button", { name: "State: filter" }));
    await click(onJob().getByRole("button", { name: "Reset" }));
    expect(tableRows()).toHaveLength(3);
  });

  it("closes with Escape and gives the focus back", async () => {
    stored = twoJobs();
    await open();
    await openFeed("Stars");
    const head = onJob().getByRole("button", { name: "Name: filter" });
    await click(head);
    const field = onJob().getByLabelText("Column “Name”: contains");
    expect(field).toHaveFocus();
    fireEvent.keyDown(field, { key: "Escape" });
    expect(onJob().queryByLabelText("Column “Name”: contains")).toBeNull();
    expect(head).toHaveFocus();
  });
});

describe("B6: a row opens the record and there is a way back", () => {
  it("returns to the job with its ticks and filter, on the row that was opened", async () => {
    stored = twoJobs();
    await open();
    await openFeed("Stars");
    await tick("b");
    await click(onJob().getByRole("button", { name: "c" }));

    expect(jobScreen()).toBeNull();
    expect(screen.getByTestId("record-title")).toHaveTextContent("c");
    const back = screen.getByRole("button", { name: "Back to Stars" });
    expect(back).toHaveFocus();
    await click(back);

    expect(screen.queryByRole("button", { name: "Back to Stars" })).toBeNull();
    expect(onJob().getByRole("checkbox", { name: "Take b" })).not.toBeChecked();
    expect(onJob().getByRole("button", { name: "c" })).toHaveFocus();
  });
});

describe("B7: 123 files", () => {
  it("lists them all with the count on the button", async () => {
    stored = Array.from({ length: 123 }, (_, i) => member(`part ${i + 1}`));
    await open();
    await openFeed("Stars");
    expect(tableRows()).toHaveLength(123);
    expect(jobStart()).toHaveTextContent("Get texts: 123 records");
    await click(jobStart());
    expect(started()).toHaveLength(8);
  });
});

const completed = { kind: "completed", transcriptPath: "C:\\Out\\t.txt", summary: "" };
/** Each download waits for the test to answer it. */
function held() {
  const waiting: Array<{ args: Record<string, unknown>; answer: (value: unknown) => void }> = [];
  replies.acquire_media_item = (args) =>
    new Promise((answer) => waiting.push({ args, answer }));
  return async (value: unknown = completed) => {
    waiting.shift()!.answer(value);
    await settle();
  };
}
const oneAtATime = { ...local, acquireConcurrency: 1 };
const four = () => [member("a"), member("b"), member("c"), member("d"), record("alone")];

describe("C8: while the job runs", () => {
  it("tells the progress and the current file and can open the results", async () => {
    stored = four();
    const answer = held();
    await open(oneAtATime);
    await openFeed("Stars");
    await click(jobStart());
    await answer();

    const run = onJob().getByTestId("job-run");
    expect(run).toHaveTextContent("1 of 4 done");
    expect(run).toHaveTextContent("Now: b");
    expect(screen.queryByTestId("job-start")).toBeNull();
    await click(within(run).getByRole("button", { name: "Open the folder of results" }));
    expect(calls("plugin:opener|reveal_item_in_dir")[0].paths).toEqual(["C:\\Out\\t.txt"]);
  });

  it("stops this job and starts nothing more", async () => {
    stored = four();
    const answer = held();
    await open(oneAtATime);
    await openFeed("Stars");
    await click(jobStart());
    await click(onJob().getByRole("button", { name: "Stop" }));
    await answer({ kind: "cancelled" });

    expect(started()).toEqual([media("a")]);
    expect(calls("cancel_queue_job")).toHaveLength(1);
    expect(onJob().queryByTestId("job-run")).toBeNull();
    expect(jobStart()).toHaveTextContent("Get texts: 4 records");
  });
});

describe("C8: the keyboard is not left behind", () => {
  it("moves the focus to Stop after the start and back after the stop", async () => {
    stored = four();
    const answer_ = held();
    await open(oneAtATime);
    await openFeed("Stars");
    await click(jobStart());
    expect(onJob().getByRole("button", { name: "Stop" })).toHaveFocus();
    expect(onJob().getByRole("checkbox", { name: "Take b" })).toBeDisabled();

    await click(onJob().getByRole("button", { name: "Stop" }));
    await answer_({ kind: "cancelled" });
    expect(jobStart()).toHaveFocus();
  });
});

describe("C9: retry failed", () => {
  it("lets the other files finish when one fails", async () => {
    stored = four();
    replies.acquire_media_item = (args) => {
      if (String(args.source).includes("b.mp4")) throw "disk is full";
      return completed;
    };
    await open(oneAtATime);
    await openFeed("Stars");
    await click(jobStart());
    await settle();

    expect(started()).toHaveLength(4);
    expect(onJob().getByTestId("job-state")).toHaveTextContent("3 of 4 done");
    expect(onJob().getByTestId("job-state")).toHaveTextContent("1 failed");
  });

  it("starts the failed files of the job again, and only those", async () => {
    stored = [
      member("a", done),
      member("b", failed),
      member("c"),
      record("alone", failed),
    ];
    await open();
    await openFeed("Stars");
    await click(onJob().getByRole("button", { name: "Retry failed: 1" }));

    expect(started()).toEqual([media("b")]);
  });

  it("asks before sending several of them", async () => {
    stored = [member("a", failed), member("b", failed)];
    await open(cloud);
    await openFeed("Stars");
    await click(onJob().getByRole("button", { name: "Retry failed: 2" }));

    expect(dialog()).toHaveTextContent("2 records");
    await answer("Cancel");
    expect(started()).toEqual([]);
  });

  it("shows the failed files through the filter of the state column", async () => {
    stored = [member("a", done), member("b", failed), member("c")];
    await open();
    await openFeed("Stars");
    await click(onJob().getByRole("button", { name: "Show failed" }));
    expect(tableRows()).toHaveLength(1);
    expect(tableRows()[0]).toHaveTextContent("b");
  });
});

describe("C10: remove the whole job", () => {
  it("asks with the count and keeps the job on Cancel", async () => {
    stored = twoJobs();
    await open();
    await openFeed("Stars");
    await click(onJob().getByRole("button", { name: "Remove from list" }));

    expect(dialog()).toHaveTextContent("3 records");
    await answer("Cancel");
    expect(rows()).toHaveLength(3);
  });

  it("removes its records and no others, and deletes no saved file", async () => {
    stored = [
      member("a", { ...done, transcriptPath: "C:\\Out\\a.txt" }),
      member("b"),
      record("alone"),
    ];
    await open();
    await openFeed("Stars");
    await click(onJob().getByRole("button", { name: "Remove from list" }));
    await answer("Remove 2 records");
    await saveWait();

    expect(jobScreen()).toBeNull();
    expect(rows()).toHaveLength(1);
    const saved = calls("save_ui_queue").slice(-1)[0].items as QueueItem[];
    expect(saved.map((it) => it.id)).toEqual(["alone"]);
    expect(calls("discard_artifact")).toEqual([]);
  });

  it("stops a running job without starting its next file", async () => {
    stored = four();
    const answer_ = held();
    await open(oneAtATime);
    await openFeed("Stars");
    await click(jobStart());
    await click(onJob().getByRole("button", { name: "Remove from list" }));
    await answer("Remove 4 records");
    await answer_({ kind: "cancelled" });

    expect(started()).toEqual([media("a")]);
    expect(rows()).toHaveLength(1);
  });
});

const twoFailed = () => [
  member("a", { acquire: { status: "error", attempts: 1, detail: "disk full" } }),
  member("b", { acquire: { status: "error", attempts: 1, detail: "no access" } }),
  member("c", done),
];
/** The sound goes to a service nothing was allowed to go to yet. */
const unconsented = () => [
  { kind: "recognition", host: "api.example.com", local: false, parts: ["audio"] },
];

describe("QA: records change only after the answer", () => {
  it("keeps the failed records when the question of Retry failed is cancelled", async () => {
    stored = twoFailed();
    await open(cloud);
    await openFeed("Stars");
    await click(onJob().getByRole("button", { name: "Retry failed: 2" }));
    await answer("Cancel");
    await saveWait();

    expect(started()).toEqual([]);
    expect(onJob().getByTestId("job-state")).toHaveTextContent("2 failed");
    expect(onJob().getByRole("button", { name: "Retry failed: 2" })).toBeInTheDocument();
    expect(calls("save_ui_queue").flatMap((c) => c.items as QueueItem[]).map((it) => it.acquire.status))
      .not.toContain("pending");
  });

  it("offers no retry while something is lacking and says what", async () => {
    stored = twoFailed();
    render(
      <QueuePanel settings={{ ...local, outputDir: "" }} readinessComplete={false} blocker="output" />,
    );
    await settle();
    await openFeed("Stars");

    expect(onJob().getByRole("button", { name: "Retry failed: 2" })).toBeDisabled();
    expect(onJob().getByTestId("not-ready")).toBeInTheDocument();
  });

  it("keeps a finished record when its redo in another language is refused", async () => {
    stored = [record("talk", { ...done, transcriptPath: "C:\\Out\\talk.txt", detectedLanguage: "en" })];
    replies.pending_sends = unconsented;
    await open(cloud);
    await click(rows()[0].querySelector(".feed-item")!);
    await press("Choose language");
    const detected = within(screen.getByTestId("record-detected-language"));
    fireEvent.change(detected.getByRole("combobox"), { target: { value: "de" } });
    await press("Transcribe again");
    await answer(/^Don't send/);
    await saveWait();

    expect(started()).toEqual([]);
    expect(calls("save_ui_queue").flatMap((c) => c.items as QueueItem[]).map((it) => it.transcribe.status))
      .not.toContain("pending");
  });

  it("keeps a stopped record stopped when sending is refused", async () => {
    stored = [record("talk", { acquire: { status: "cancelled", attempts: 1 } })];
    replies.pending_sends = unconsented;
    await open(cloud);
    await click(rows()[0].querySelector(".feed-item")!);
    await press("Continue");
    await answer(/^Don't send/);

    expect(screen.getByRole("button", { name: "Continue" })).toBeInTheDocument();
  });

  it("shows all files again after the failed ones are retried", async () => {
    stored = [member("a", done), member("b", failed), member("c")];
    await open();
    await openFeed("Stars");
    await click(onJob().getByRole("button", { name: "Show failed" }));
    await click(onJob().getByRole("button", { name: "Retry failed: 1" }));

    expect(started()).toEqual([media("b")]);
    expect(tableRows()).toHaveLength(3);
  });
});

describe("QA: a job of links without yt-dlp", () => {
  const links = (over: Partial<QueueItem> = {}) =>
    ["1", "2"].map((n) =>
      member(n, { kind: "url", source: `https://castbox.fm/episode/${n}`, ...over }),
    );

  it.each([
    ["waiting", {}],
    ["failed", failed],
  ])("says what is lacking for %s links", async (_name, over) => {
    stored = links(over);
    render(<QueuePanel settings={local} readinessComplete={true} ytDlpAvailable={false} />);
    await settle();
    await openFeed("Stars");

    expect(onJob().getByTestId("not-ready")).toHaveTextContent("downloading links");
  });
});

describe("QA: a folder added again when part of it is done", () => {
  it("says it once, with the number", async () => {
    const paths = names("D:\\media\\Stars", 40);
    stored = paths.slice(0, 30).map((source, i) => member(`d${i}`, { ...done, source }));
    await open();
    await addFolder("D:\\media\\Stars", paths);

    const notices = jobScreen()!.querySelectorAll(".exists-notice");
    expect(notices).toHaveLength(1);
    expect(notices[0]).toHaveTextContent("30");
  });
});

describe("QA: a record of a job is not started from elsewhere", () => {
  it("stays out of the add screen when its job shrinks to one", async () => {
    stored = [member("a", done), member("b"), record("alone")];
    await open();
    await openFeed("Stars");
    await tick("b");
    await press("Actions with the list");
    await press("Clear finished");

    expect(screen.getByTestId("start-queue")).toHaveTextContent(/^Get text$/);
    await click(screen.getByTestId("start-queue"));
    expect(started()).toEqual([media("alone")]);
  });

  it("is started from its own screen", async () => {
    stored = [member("b"), record("alone")];
    await open();
    await openFeed("b");
    await click(screen.getByTestId("start-queue"));
    expect(started()).toEqual([media("b")]);
  });
});

describe("QA: removing a job with in-app recognition and a running one", () => {
  it("says in the question that the run stops", async () => {
    stored = four();
    held();
    await open(oneAtATime);
    await openFeed("Stars");
    await click(onJob().getByRole("button", { name: "Remove from list" }));
    expect(dialog()).not.toHaveTextContent("will be stopped");
    await answer("Cancel");

    await click(jobStart());
    await click(onJob().getByRole("button", { name: "Remove from list" }));
    expect(dialog()).toHaveTextContent("The work in progress will be stopped.");
  });
});
