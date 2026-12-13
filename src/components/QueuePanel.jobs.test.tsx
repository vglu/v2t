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
    await click(within(rows()[0]).getByRole("button"));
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
