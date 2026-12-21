/**
 * Card 54: a queue that was not read must not be overwritten.
 *
 * The real <QueuePanel/> with the real `invokeSafe` and runners is rendered and
 * only the Tauri transport is replaced (`mockIPC`).
 */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import i18n from "../i18n";
import { defaultAppSettings } from "../types/settings";
import type { QueueItem } from "../types/queue";
import { asArtifact, storedState } from "../lib/queueLifecycle/testPorts";
import stageFailure from "../test-fixtures/stage-failure.json";
import { clearAll, openRecord } from "../test/records";
import { QueuePanel } from "./QueuePanel";

const LOAD_ERROR =
  "open queue db: database is locked\nQueue database: C:\\data\\v2t-queue.db";

/** Longer than the 400 ms save debounce. */
const AFTER_DEBOUNCE_MS = 600;

// The real panel saves after a real 400 ms debounce, and a test waits for it up
// to three times: about 2.5 s on an idle machine, over the default 5 s when the
// machine is busy and every render in between is slower. Only the limit is
// raised; what each test waits for and checks is the same.
vi.setConfig({ testTimeout: 30_000 });

type Handler = (args: Record<string, unknown>) => unknown;

let saved: QueueItem[][] = [];
let calls: string[] = [];

const lastSaved = () => saved[saved.length - 1];
const savedSources = () => lastSaved()?.map((it) => it.source);

function mockBackend(handlers: Record<string, Handler>) {
  mockWindows("main");
  mockIPC((cmd, args) => {
    calls.push(cmd);
    if (cmd === "save_ui_queue") {
      // Snapshot: the panel keeps mutating its item objects in place.
      saved.push(structuredClone((args as { items: QueueItem[] }).items));
      return null;
    }
    if (cmd === "load_ui_queue_state") {
      // The `load_ui_queue` handlers below answer with the stored rows; the
      // command adds what is on disk.
      const rows = handlers.load_ui_queue?.({}) as QueueItem[] | Promise<QueueItem[]> | null;
      return rows instanceof Promise ? rows.then(storedState) : rows && storedState(rows);
    }
    const handler = handlers[cmd];
    return handler ? handler((args ?? {}) as Record<string, unknown>) : null;
  });
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function storedItem(id: string): QueueItem {
  return {
    id,
    kind: "url",
    source: `https://example.com/${id}`,
    displayLabel: `stored-${id}`,
    language: null,
    acquire: { status: "pending", attempts: 0 },
    transcribe: { status: "pending", attempts: 0 },
  };
}

const completed = {
  kind: "completed",
  transcriptPath: "C:\\Out\\a.txt",
  summary: "Saved: C:\\Out\\a.txt",
};

// Several records are started here: a service on this computer, so nothing asks first (card 138).
const settings = {
  ...defaultAppSettings,
  outputDir: "C:\\Out",
  apiBaseUrl: "http://127.0.0.1:1/v1",
};

async function settle(ms = 30) {
  await act(async () => {
    await new Promise((r) => setTimeout(r, ms));
  });
}

/** Wait until a save, if one is due, has happened. `act` runs effects only when
 * its scope ends, so the debounce timer needs a second wait to fire. */
async function afterDebounce() {
  await settle();
  await settle(AFTER_DEBOUNCE_MS);
}

async function renderPanel() {
  render(<QueuePanel settings={settings} readinessComplete={true} />);
  await settle();
}

async function click(element: HTMLElement) {
  fireEvent.click(element);
  await settle();
}

async function addUrl(url: string) {
  fireEvent.change(screen.getByTestId("url-input"), { target: { value: url } });
  await click(screen.getByTestId("add-urls"));
}

const button = (name: string | RegExp) => screen.getByRole("button", { name });
const loadAlert = () => screen.getByTestId("queue-load-error");
const retry = () => within(loadAlert()).getByRole("button");
const rows = () => screen.queryAllByTestId("queue-row");
const logText = () => screen.getByTestId("queue-log").textContent ?? "";

beforeEach(() => {
  saved = [];
  calls = [];
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

describe("a queue that was not read is never written", () => {
  const failing: Handler = () => {
    throw LOAD_ERROR;
  };

  it("shows the reason and a Retry button", async () => {
    mockBackend({ load_ui_queue: failing });
    await renderPanel();

    expect(loadAlert()).toHaveAttribute("role", "alert");
    expect(loadAlert()).toHaveTextContent("database is locked");
    expect(loadAlert()).toHaveTextContent("will not be kept");
    expect(retry()).toHaveTextContent("Retry");
    expect(retry()).toBeEnabled();
    expect(logText()).toContain("database is locked");
  });

  it("lets the user add, run and clear items without ever saving", async () => {
    mockBackend({
      load_ui_queue: failing,
      acquire_media_item: () => completed,
    });
    await renderPanel();

    await addUrl("https://example.com/new");
    await afterDebounce();
    await click(screen.getByTestId("start-queue"));
    await afterDebounce();
    expect(calls).toContain("acquire_media_item");
    expect(screen.getByTestId(/^job-status-/)).toHaveTextContent("done");
    await click(button("Actions with the list"));
    await click(button("Clear finished"));
    await addUrl("https://example.com/second");
    clearAll(); await settle();
    await afterDebounce();

    expect(calls).not.toContain("save_ui_queue");
  });

  it("treats an answer that is not a list as a failed read", async () => {
    mockBackend({ load_ui_queue: () => null });
    await renderPanel();

    await addUrl("https://example.com/new");
    await afterDebounce();

    expect(loadAlert()).toBeInTheDocument();
    expect(saved).toEqual([]);
  });

  it("keeps the block and shows the new reason when Retry fails", async () => {
    let attempt = 0;
    mockBackend({
      load_ui_queue: () => {
        attempt += 1;
        throw `reason number ${attempt}`;
      },
    });
    await renderPanel();
    await addUrl("https://example.com/new");

    await click(retry());
    await afterDebounce();

    expect(loadAlert()).toHaveTextContent("reason number 2");
    expect(retry()).toBeEnabled();
    expect(rows()).toHaveLength(1);
    expect(saved).toEqual([]);
  });
});

describe("a late read is merged with what was added meanwhile", () => {
  it("after a successful Retry, restored items first", async () => {
    let attempt = 0;
    mockBackend({
      load_ui_queue: () => {
        attempt += 1;
        if (attempt === 1) throw LOAD_ERROR;
        return [storedItem("a"), storedItem("b")];
      },
    });
    await renderPanel();
    await addUrl("https://example.com/new");

    await click(retry());
    await afterDebounce();

    expect(screen.queryByTestId("queue-load-error")).not.toBeInTheDocument();
    expect(rows()).toHaveLength(3);
    expect(savedSources()).toEqual([
      "https://example.com/a",
      "https://example.com/b",
      "https://example.com/new",
    ]);
  });

  it("without duplicate ids", async () => {
    let addedId = "";
    let attempt = 0;
    mockBackend({
      load_ui_queue: () => {
        attempt += 1;
        if (attempt === 1) throw LOAD_ERROR;
        return [storedItem("a"), storedItem(addedId)];
      },
    });
    await renderPanel();
    await addUrl("https://example.com/new");
    addedId = screen
      .getByTestId(/^job-status-/)
      .getAttribute("data-testid")!
      .replace("job-status-", "");

    await click(retry());
    await afterDebounce();

    expect(rows()).toHaveLength(2);
    expect(lastSaved()?.map((it) => it.id)).toEqual(["a", addedId]);
    // The stored row wins: it must not be lost.
    expect(lastSaved()?.[1]?.displayLabel).toBe(`stored-${addedId}`);
  });

  it("when items are added during the first read", async () => {
    const load = deferred<QueueItem[]>();
    mockBackend({ load_ui_queue: () => load.promise });
    await renderPanel();
    await addUrl("https://example.com/new");
    await afterDebounce();
    expect(saved).toEqual([]);

    load.resolve([storedItem("a")]);
    await afterDebounce();

    expect(rows()).toHaveLength(2);
    expect(savedSources()).toEqual(["https://example.com/a", "https://example.com/new"]);
  });

  it("and saves the added items when the stored queue is empty", async () => {
    const load = deferred<QueueItem[]>();
    mockBackend({ load_ui_queue: () => load.promise });
    await renderPanel();
    await addUrl("https://example.com/new");
    await afterDebounce();

    load.resolve([]);
    await afterDebounce();

    expect(savedSources()).toEqual(["https://example.com/new"]);
  });
});

describe("a late read cannot be dropped by work in progress", () => {
  it("does not start the queue while the first read or a Retry is running", async () => {
    const first = deferred<QueueItem[]>();
    const second = deferred<QueueItem[]>();
    let attempt = 0;
    mockBackend({
      load_ui_queue: () => {
        attempt += 1;
        return attempt === 1 ? first.promise : second.promise;
      },
    });
    await renderPanel();
    await addUrl("https://example.com/new");
    expect(screen.getByTestId("start-queue")).toBeDisabled();

    first.reject(LOAD_ERROR);
    await settle();
    expect(screen.getByTestId("start-queue")).toBeEnabled();

    await click(retry());
    expect(screen.getByTestId("start-queue")).toBeDisabled();
    expect(retry()).toBeDisabled();

    second.resolve([storedItem("a")]);
    await settle();
    expect(screen.getByTestId("start-queue")).toBeEnabled();
  });

  it("does not offer Retry while the queue is running", async () => {
    const acquire = deferred<unknown>();
    let attempt = 0;
    mockBackend({
      load_ui_queue: () => {
        attempt += 1;
        if (attempt === 1) throw LOAD_ERROR;
        return [storedItem("a")];
      },
      acquire_media_item: () => acquire.promise,
    });
    await renderPanel();
    await addUrl("https://example.com/new");
    await click(screen.getByTestId("start-queue"));

    expect(retry()).toBeDisabled();
    await click(retry());
    expect(attempt).toBe(1);

    acquire.resolve(completed);
    await settle();
    expect(retry()).toBeEnabled();
    await click(retry());
    await afterDebounce();

    expect(rows()).toHaveLength(2);
    expect(savedSources()).toEqual(["https://example.com/a", "https://example.com/new"]);
  });

  it("keeps restored items when Clear all was still discarding temp files", async () => {
    const discard = deferred<null>();
    let attempt = 0;
    mockBackend({
      load_ui_queue: () => {
        attempt += 1;
        if (attempt === 1) throw LOAD_ERROR;
        return [storedItem("a")];
      },
      acquire_media_item: () => ({
        kind: "ready",
        workDir: "C:\\Temp\\v2t-work-1",
        wavPaths: ["C:\\Temp\\v2t-work-1\\a.wav"],
        sourceMediaFiles: [],
        sourceMediaFilesAreAudio: false,
        date: "2026-11-26",
        displayLabel: "new",
        nTracks: 1,
        bytesOnDisk: 4,
      }),
      transcribe_artifact: () => {
        throw "boom";
      },
      discard_artifact: () => discard.promise,
    });
    await renderPanel();
    await addUrl("https://example.com/new");
    await click(screen.getByTestId("start-queue"));

    clearAll(); await settle();
    expect(calls).toContain("discard_artifact");
    await click(retry());
    discard.resolve(null);
    await afterDebounce();

    expect(rows()).toHaveLength(1);
    expect(savedSources()).toEqual(["https://example.com/a"]);
  });
});

describe("queue changes during a run", () => {
  it("retries a paused browser job without releasing or downloading its audio", async () => {
    const item = storedItem("browser");
    item.acquire.status = "done";
    item.transcribe.status = "cancelled";
    item.browserPrepared = {
      workDir: "C:\\Temp\\browser",
      tracks: [{ wavPath: "C:\\Temp\\browser\\a.wav", transcriptPath: "C:\\Out\\a.txt", skipTranscribe: false }],
      deleteAudioAfter: true,
      language: null,
      whisperModelId: "base",
      exportWebVtt: false,
    };
    mockBackend({ load_ui_queue: () => [item] });
    await renderPanel();
    openRecord(); await click(button("Retry this video"));
    await afterDebounce();

    expect(calls).not.toContain("discard_temp_work_dir");
    expect(calls).not.toContain("acquire_media_item");
    expect(lastSaved()[0].transcribe.status).toBe("pending");
    expect(lastSaved()[0].browserPrepared?.workDir).toBe("C:\\Temp\\browser");
    expect(screen.getByTestId("start-queue")).toBeEnabled();
  });

  it("retries a stopped acquisition through the real IPC chain", async () => {
    const first = deferred<unknown>();
    let attempts = 0;
    mockBackend({
      load_ui_queue: () => [storedItem("resume")],
      acquire_media_item: () => (++attempts === 1 ? first.promise : completed),
    });
    await renderPanel();
    await click(screen.getByTestId("start-queue"));
    await click(screen.getByTestId("stop-all"));
    first.reject("Job cancelled");
    await settle();
    expect(screen.getByTestId("job-status-resume")).toHaveTextContent("stopped");
    openRecord(); await click(button("Retry this video"));
    await click(screen.getByTestId("start-queue"));
    expect(screen.getByTestId("job-status-resume")).toHaveTextContent("done");
    expect(attempts).toBe(2);
  });

  it.each(["acquire", "transcribe"] as const)(
    "waits for all concurrent %s work to stop before allowing a retry",
    async (stage) => {
      const first = deferred<unknown>();
      const second = deferred<unknown>();
      const items = [storedItem("first"), storedItem("second")];
      let acquisitions = 0;
      let transcriptions = 0;
      mockBackend({
        load_ui_queue: () => items,
        acquire_media_item: () => {
          acquisitions += 1;
          if (stage === "acquire") {
            return [first.promise, second.promise][acquisitions - 1] ?? completed;
          }
          if (acquisitions > items.length) return completed;
          return {
            kind: "ready",
            workDir: `C:\\Temp\\v2t-work-${acquisitions}`,
            wavPaths: ["a.wav"],
            sourceMediaFiles: [],
            sourceMediaFilesAreAudio: false,
            date: "2026-11-26",
            displayLabel: "ready",
            nTracks: 1,
            bytesOnDisk: 4,
          };
        },
        // A retried row still has its files, so it comes back here (card 60).
        transcribe_artifact: () =>
          [first.promise, second.promise][transcriptions++] ?? completed,
      });
      render(
        <QueuePanel
          settings={{ ...settings, acquireConcurrency: 2, transcribeConcurrency: 2 }}
          readinessComplete={true}
        />,
      );
      await screen.findByText("stored-second");
      fireEvent.click(screen.getByTestId("start-queue"));
      await waitFor(() => expect(stage === "acquire" ? acquisitions : transcriptions).toBe(2));

      const stopStage = (job: typeof first) => job.reject("Job cancelled");
      await click(screen.getByTestId("stop-all"));
      await act(async () => stopStage(first));

      try {
        expect(screen.getByTestId("job-status-first")).toHaveTextContent("stopped");
        expect(screen.getByTestId("stop-all")).toBeInTheDocument();
        openRecord("stored-first");
        expect(button("Retry this video")).toBeDisabled();
      } finally {
        await act(async () => stopStage(second));
      }

      expect(screen.queryByTestId("stop-all")).not.toBeInTheDocument();
      expect(screen.getByTestId("job-status-second")).toHaveTextContent("stopped");
      openRecord("stored-first");
      await click(button("Retry this video"));
      await click(screen.getByTestId("start-queue"));
      await waitFor(() => expect(screen.getByTestId("job-status-first")).toHaveTextContent("done"));
      expect(screen.getByTestId("job-status-second")).toHaveTextContent("stopped");
      expect(screen.queryByTestId("stop-all")).not.toBeInTheDocument();
    },
  );

  it("keeps an item added during acquire in the list and saved queue", async () => {
    const acquire = deferred<unknown>();
    mockBackend({ load_ui_queue: () => [], acquire_media_item: () => acquire.promise });
    await renderPanel();
    await addUrl("https://example.com/first");
    await click(screen.getByTestId("start-queue"));
    await addUrl("https://example.com/second");

    acquire.resolve(completed);
    await afterDebounce();

    expect(rows()).toHaveLength(2);
    expect(savedSources()).toEqual(["https://example.com/first", "https://example.com/second"]);
    expect(calls.filter((cmd) => cmd === "acquire_media_item")).toHaveLength(1);
  });

  it("does not restore cleared completed items after a runner update", async () => {
    const acquire = deferred<unknown>();
    const done = storedItem("done");
    done.acquire.status = "done";
    done.transcribe.status = "done";
    mockBackend({ load_ui_queue: () => [done, storedItem("pending")], acquire_media_item: () => acquire.promise });
    await renderPanel();
    await click(screen.getByTestId("start-queue"));
    await click(button("Actions with the list"));
    await click(button("Clear finished"));
    expect(rows()).toHaveLength(1);

    acquire.resolve(completed);
    await afterDebounce();

    expect(rows()).toHaveLength(1);
    expect(savedSources()).toEqual(["https://example.com/pending"]);
  });

  it("keeps a pending row's edited language and uses it when that row starts", async () => {
    const first = deferred<unknown>();
    const languages: unknown[] = [];
    mockBackend({
      load_ui_queue: () => [storedItem("first"), storedItem("second")],
      acquire_media_item: (args) => {
        languages.push((args.settings as { language: unknown }).language);
        return languages.length === 1 ? first.promise : completed;
      },
    });
    await renderPanel();
    await click(screen.getByTestId("start-queue"));
    openRecord("stored-second");
    fireEvent.change(screen.getByRole("combobox", { name: /stored-second/ }), { target: { value: "uk" } });
    await settle();

    first.resolve(completed);
    await afterDebounce();

    expect(languages).toEqual([null, "uk"]);
    expect(lastSaved()?.find((item) => item.id === "second")?.language).toBe("uk");
  });

  it("waits for both acquires after Stop before Retry restores and saves merged rows", async () => {
    const first = deferred<unknown>();
    const second = deferred<unknown>();
    let reads = 0;
    let acquires = 0;
    mockBackend({
      load_ui_queue: () => {
        reads += 1;
        if (reads === 1) throw LOAD_ERROR;
        return [storedItem("restored")];
      },
      acquire_media_item: () => (++acquires === 1 ? first.promise : second.promise),
    });
    render(<QueuePanel settings={{ ...settings, acquireConcurrency: 2 }} readinessComplete={true} />);
    await settle();
    await addUrl("https://example.com/first");
    await addUrl("https://example.com/second");
    await click(screen.getByTestId("start-queue"));
    expect(acquires).toBe(2);
    await click(screen.getByTestId("stop-all"));
    first.reject("Job cancelled");
    await settle();
    expect(retry()).toBeDisabled();
    second.reject("Job cancelled");
    await settle();
    expect(retry()).toBeEnabled();
    await click(retry());
    await afterDebounce();

    expect(rows()).toHaveLength(3);
    expect(savedSources()).toEqual([
      "https://example.com/restored",
      "https://example.com/first",
      "https://example.com/second",
    ]);
    expect(lastSaved().map((item) => item.acquire.status)).toEqual([
      "pending", "cancelled", "cancelled",
    ]);
  });

  it("keeps Retry disabled until Stop releases a waiting browser job's reservation", async () => {
    const transcribe = deferred<unknown>();
    const release = deferred<null>();
    const first = storedItem("first");
    const browser = storedItem("browser");
    first.acquire.status = "done";
    first.artifact = asArtifact({
      workDir: "C:\\Temp\\first",
      wavPaths: ["C:\\Temp\\first\\a.wav"],
      sourceMediaFiles: [],
      sourceMediaFilesAreAudio: false,
      date: "2026-11-26",
      displayLabel: "first",
      nTracks: 1,
      bytesOnDisk: 4,
    });
    browser.acquire.status = "done";
    browser.browserPrepared = {
      workDir: "C:\\Temp\\browser",
      tracks: [{ wavPath: "C:\\Temp\\browser\\a.wav", transcriptPath: "C:\\Out\\a.txt", skipTranscribe: false }],
      deleteAudioAfter: true,
      language: null,
      whisperModelId: "base",
      exportWebVtt: false,
    };
    mockBackend({
      load_ui_queue: () => [first, browser],
      transcribe_artifact: () => transcribe.promise,
      release_queue_job_slot: () => release.promise,
    });
    render(<QueuePanel settings={{ ...settings, transcribeConcurrency: 1 }} readinessComplete={true} />);
    await screen.findByText("stored-browser");
    await click(screen.getByTestId("start-queue"));
    expect(calls).toContain("transcribe_artifact");
    await click(screen.getByTestId("stop-transcription"));
    expect(calls).toContain("release_queue_job_slot");
    await act(async () => transcribe.resolve(completed));

    openRecord("stored-browser");
    const retryBrowser = button("Retry this video");
    try {
      expect(retryBrowser).toBeDisabled();
    } finally {
      await act(async () => release.resolve(null));
    }
    expect(retryBrowser).toBeEnabled();
  });

});

const holdingItem = (id: string, transcribe: "pending" | "cancelled" | "error" = "pending"): QueueItem => ({
  ...storedItem(id),
  acquire: { status: "done", attempts: 1 },
  transcribe: { status: transcribe, attempts: 0 },
  artifact: asArtifact({
    workDir: `C:\\Temp\\v2t-work-${id}`,
    wavPaths: [`C:\\Temp\\v2t-work-${id}\\a.wav`],
    sourceMediaFiles: [],
    sourceMediaFilesAreAudio: false,
    date: "2026-12-03",
    displayLabel: id,
    nTracks: 1,
    bytesOnDisk: 4,
  }),
});

const browserItem = (id: string, transcribe: "cancelled" | "error"): QueueItem => ({
  ...holdingItem(id, transcribe),
  artifact: undefined,
  browserPrepared: {
    workDir: `C:\\Temp\\v2t-work-${id}`,
    tracks: [],
    deleteAudioAfter: true,
    language: null,
    whisperModelId: "base",
    exportWebVtt: false,
  },
});

describe("card 60: Stop keeps what was downloaded", () => {
  it.each(["stop-transcription", "stop-all"])(
    "%s: Retry transcribes the same files without downloading",
    async (stopButton) => {
      const first = deferred<unknown>();
      const artifacts: unknown[] = [];
      mockBackend({
        load_ui_queue: () => [holdingItem("kept")],
        transcribe_artifact: (args) => {
          artifacts.push(args.artifact);
          return artifacts.length === 1 ? first.promise : completed;
        },
      });
      await renderPanel();
      await click(screen.getByTestId("start-queue"));
      await click(screen.getByTestId(stopButton));
      await act(async () => first.reject("Job cancelled"));
      await afterDebounce();

      expect(calls).not.toContain("discard_artifact");
      expect(lastSaved()[0].artifact?.workDir).toBe("C:\\Temp\\v2t-work-kept");

      openRecord(); await click(button("Retry this video"));
      await click(screen.getByTestId("start-queue"));

      expect(screen.getByTestId("job-status-kept")).toHaveTextContent("done");
      expect(artifacts).toHaveLength(2);
      expect(artifacts[1]).toEqual(artifacts[0]);
      expect(calls).not.toContain("acquire_media_item");
    },
  );

  it("stop transcription with full cap ends the run", async () => {
    const transcribe = deferred<unknown>();
    const acquire = deferred<unknown>();
    let acquires = 0;
    mockBackend({
      load_ui_queue: () => [holdingItem("a"), storedItem("b"), storedItem("c")],
      transcribe_artifact: () => transcribe.promise,
      acquire_media_item: () => (++acquires === 1 ? acquire.promise : completed),
    });
    render(
      <QueuePanel
        settings={{ ...settings, acquireConcurrency: 1, maxPendingArtifacts: 2 }}
        readinessComplete={true}
      />,
    );
    await settle();
    await click(screen.getByTestId("start-queue"));
    await click(screen.getByTestId("stop-transcription"));
    await act(async () => transcribe.reject("Job cancelled"));
    await act(async () => acquire.resolve(ready));
    await afterDebounce();

    // The paused files of this run still take their place.
    expect(acquires).toBe(1);
    expect(screen.queryByTestId("stop-all")).not.toBeInTheDocument();
    expect(lastSaved().find((it) => it.id === "c")?.acquire.status).toBe("waiting");

    // Paused files of an earlier run do not.
    await click(screen.getByTestId("start-queue"));
    expect(acquires).toBeGreaterThan(1);
  });
});

describe("card 60: releasing the files", () => {
  const items = () => [
    holdingItem("paused", "cancelled"),
    holdingItem("failed", "error"),
    browserItem("browserPaused", "cancelled"),
    browserItem("browserFailed", "error"),
  ];

  it("Clear all releases every row that holds files", async () => {
    const released: string[] = [];
    const slots: unknown[] = [];
    mockBackend({
      load_ui_queue: items,
      discard_artifact: (args) => {
        released.push((args.artifact as { workDir: string }).workDir);
        return null;
      },
      discard_temp_work_dir: (args) => {
        released.push(args.workDir as string);
        return null;
      },
      release_queue_job_slot: (args) => {
        slots.push(args.jobId);
        return null;
      },
    });
    await renderPanel();
    clearAll(); await settle();

    expect(released.sort()).toEqual(
      ["browserFailed", "browserPaused", "failed", "paused"].map((id) => `C:\\Temp\\v2t-work-${id}`),
    );
    expect(slots.sort()).toEqual(["browserFailed", "browserPaused"]);
    expect(rows()).toHaveLength(0);
  });

  it("Clear all logs every failed release and still clears", async () => {
    const fail = (what: string) => () => {
      throw `locked ${what}`;
    };
    mockBackend({
      load_ui_queue: items,
      discard_artifact: (args) => fail((args.artifact as { workDir: string }).workDir)(),
      discard_temp_work_dir: (args) => fail(args.workDir as string)(),
    });
    await renderPanel();
    clearAll(); await settle();

    for (const id of ["paused", "failed", "browserPaused", "browserFailed"]) {
      expect(logText()).toContain(`locked C:\\Temp\\v2t-work-${id}`);
    }
    expect(rows()).toHaveLength(0);
  });

  it("Retry download releases what the row held", async () => {
    const stale = browserItem("stale", "cancelled");
    stale.acquire.status = "error";
    mockBackend({
      load_ui_queue: () => [stale],
      discard_temp_work_dir: () => {
        throw "locked stale";
      },
    });
    await renderPanel();
    openRecord(); await click(button("Retry this video"));

    expect(calls).toContain("discard_temp_work_dir");
    expect(logText()).toContain("locked stale");
  });
});

const ready = {
  kind: "ready",
  workDir: "C:\\Temp\\v2t-work-1",
  wavPaths: ["C:\\Temp\\v2t-work-1\\a.wav"],
  sourceMediaFiles: [],
  sourceMediaFilesAreAudio: false,
  date: "2026-12-03",
  displayLabel: "late",
  nTracks: 1,
  bytesOnDisk: 4,
};

describe("card 60: a download that finishes after Stop is not thrown away", () => {
  async function startAndStop(stopButton: string, items = [storedItem("late")]) {
    const acquire = deferred<unknown>();
    const transcribed: unknown[] = [];
    mockBackend({
      load_ui_queue: () => items,
      acquire_media_item: () => acquire.promise,
      transcribe_artifact: (args) => {
        transcribed.push(args);
        return { transcriptPath: "C:\\Out\\late.txt", summary: "Saved" };
      },
    });
    await renderPanel();
    await click(screen.getByTestId("start-queue"));
    await click(screen.getByTestId(stopButton));
    return { acquire, transcribed };
  }

  const status = () => screen.getByTestId("job-status-late").textContent;

  it("Stop downloads: the audio goes on to transcription", async () => {
    const { acquire, transcribed } = await startAndStop("stop-downloads");
    await act(async () => acquire.resolve(ready));
    await afterDebounce();

    expect(transcribed).toHaveLength(1);
    expect(status()).toBe("done");
  });

  it.each(["stop-transcription", "stop-all"])("%s: the audio is paused", async (stopButton) => {
    const { acquire, transcribed } = await startAndStop(stopButton);
    await act(async () => acquire.resolve(ready));
    await afterDebounce();

    expect(transcribed).toHaveLength(0);
    expect(lastSaved()[0].acquire.status).toBe("done");
    expect(lastSaved()[0].transcribe.status).toBe("cancelled");
  });

  it("a finished transcript is shown as done", async () => {
    const { acquire } = await startAndStop("stop-all");
    await act(async () => acquire.resolve(completed));
    await afterDebounce();

    expect(status()).toBe("done");
    expect(lastSaved()[0].transcriptPath).toBe(completed.transcriptPath);
  });
});

describe("card 60: the language of a downloaded row", () => {
  it("changed while the row waits, is the one transcription gets", async () => {
    const first = deferred<unknown>();
    const languages: unknown[] = [];
    const waiting = (id: string): QueueItem => ({
      ...storedItem(id),
      acquire: { status: "done", attempts: 1 },
      artifact: asArtifact({ ...ready, displayLabel: id }),
    });
    mockBackend({
      load_ui_queue: () => [waiting("a"), waiting("b")],
      transcribe_artifact: (args) => {
        languages.push((args.settings as { language: unknown }).language);
        return languages.length === 1 ? first.promise : completed;
      },
    });
    await renderPanel();
    await click(screen.getByTestId("start-queue"));
    openRecord("stored-b");
    fireEvent.change(screen.getByRole("combobox", { name: /stored-b/ }), { target: { value: "uk" } });
    await settle();
    await act(async () => first.resolve(completed));
    await afterDebounce();

    expect(languages).toEqual([null, "uk"]);
    expect(lastSaved().find((it) => it.id === "b")?.language).toBe("uk");
  });
});

describe("card 60: a failed transcribe stage", () => {
  async function failWith(failure: Record<string, unknown>) {
    const artifacts: unknown[] = [];
    mockBackend({
      load_ui_queue: () => [holdingItem("brief")],
      transcribe_artifact: (args) => {
        artifacts.push(args.artifact);
        if (artifacts.length === 1) throw failure;
        return completed;
      },
      acquire_media_item: () => completed,
    });
    const brief = { ...settings, generateBrief: true, geminiApiKey: "test-key" };
    render(<QueuePanel settings={brief} readinessComplete={true} />);
    await settle();
    await click(screen.getByTestId("start-queue"));
    await afterDebounce();
    return artifacts;
  }

  const status = () => screen.getByTestId("job-status-brief").textContent;

  it("Brief FailJob: the row keeps the text, offers to open it and to retry", async () => {
    const artifacts = await failWith(stageFailure);

    expect(status()).toBe("error");
    expect(logText()).toContain("Brief generation failed: boom");
    expect(lastSaved()[0].transcriptPath).toBe("C:\\Out\\a.txt");
    expect(lastSaved()[0].artifact).toBeDefined();
    openRecord();
    expect(button("Show in folder")).toBeEnabled();
    expect(button("Open text file")).toBeEnabled();
    // Brief alone is repeated by Retry; its own button is for finished rows.
    expect(screen.queryByRole("button", { name: "Make a summary" })).toBeNull();

    openRecord(); await click(button("Retry this video"));
    await click(screen.getByTestId("start-queue"));
    expect(status()).toBe("done");
    expect(button("Make a summary")).toBeEnabled();
    expect(artifacts).toHaveLength(2);
    expect(calls).not.toContain("acquire_media_item");
  });

  it("a cancelled stage is cancelled, not an error, and keeps the written text", async () => {
    await failWith({ ...stageFailure, message: "Job cancelled", cancelled: true });

    expect(status()).toBe("stopped");
    expect(lastSaved()[0].transcriptPath).toBe("C:\\Out\\a.txt");
    openRecord();
    expect(button("Open text file")).toBeEnabled();
  });

  it("lost files are forgotten, so Retry downloads again", async () => {
    await failWith({
      message: "whisper failed",
      cancelled: false,
      transcriptPath: null,
      artifact: "missing",
    });

    expect(status()).toBe("error");
    expect(logText()).toContain("whisper failed");
    expect(lastSaved()[0].artifact).toBeUndefined();

    openRecord(); await click(button("Retry this video"));
    await click(screen.getByTestId("start-queue"));
    expect(calls).toContain("acquire_media_item");
    expect(status()).toBe("done");
  });
});

describe("jobIndex of a retried row", () => {
  // Card 12 / design C6: `{index}` in the filename template follows this number
  // (see compose_tests.rs for the name), so a repeat must not shift it.
  it("is the row's place at its first run, so Clear done does not shift it", async () => {
    const indexes: unknown[] = [];
    let attempts = 0;
    mockBackend({
      load_ui_queue: () => [storedItem("a"), storedItem("b")],
      acquire_media_item: (args) => {
        indexes.push(args.jobIndex);
        attempts += 1;
        if (attempts === 2) throw "boom";
        return completed;
      },
    });
    await renderPanel();
    await click(screen.getByTestId("start-queue"));
    await click(button("Actions with the list"));
    await click(button("Clear finished"));
    openRecord(); await click(button("Retry this video"));
    await click(screen.getByTestId("start-queue"));

    expect(indexes).toEqual([1, 2, 2]);
  });
});

describe("a refused intent is said, not passed over", () => {
  it("Retry download that cannot delete the old files tells why", async () => {
    let locked = true;
    // Only a row stored by an older build holds files while it needs a download.
    mockBackend({
      load_ui_queue: () => [
        {
          ...storedItem("a"),
          acquire: { status: "error", attempts: 1 },
          artifact: asArtifact({ ...ready, displayLabel: "a" }),
        },
      ],
      discard_artifact: () => {
        if (locked) throw "file is in use";
        return null;
      },
    });
    await renderPanel();

    openRecord(); await click(button("Retry this video"));

    const alert = screen.getByTestId("queue-retry-error");
    expect(alert).toHaveAttribute("role", "alert");
    expect(alert).toHaveTextContent("stored-a");
    expect(alert).toHaveTextContent("could not delete the old files");
    expect(logText()).toContain("file is in use");
    expect(logText()).not.toContain("Retry enqueued");

    locked = false;
    openRecord(); await click(button("Retry this video"));

    expect(screen.queryByTestId("queue-retry-error")).not.toBeInTheDocument();
    expect(logText()).toContain("Retry enqueued: stored-a");
  });

  it("a refused Start logs the reason, not a run", async () => {
    mockBackend({ load_ui_queue: () => [storedItem("a")] });
    render(<QueuePanel settings={{ ...settings, outputDir: "" }} readinessComplete={true} />);
    await settle();

    await click(screen.getByTestId("start-queue"));

    expect(logText()).toContain("Queue not started: Choose output folder in Settings");
    expect(logText()).not.toContain("Starting queue");
    expect(logText()).not.toContain("Queue idle");
  });

  it("an accepted Start still logs its beginning and end", async () => {
    mockBackend({ load_ui_queue: () => [storedItem("a")], acquire_media_item: () => completed });
    await renderPanel();

    await click(screen.getByTestId("start-queue"));

    expect(logText()).toContain("Starting queue (1 job(s))");
    expect(logText()).toContain("Queue idle");
  });

  it("Clear all during a run stops the queue first, then clears", async () => {
    const acquire = deferred<unknown>();
    mockBackend({ load_ui_queue: () => [storedItem("a")], acquire_media_item: () => acquire.promise });
    await renderPanel();
    await click(screen.getByTestId("start-queue"));

    clearAll(); await settle();

    // Nothing is removed while the job still runs; it is asked to stop.
    expect(calls).toContain("cancel_queue_job");
    expect(rows()).toHaveLength(1);
    expect(logText()).not.toContain("Cleared queue");

    await act(async () => acquire.reject("Job cancelled"));
    // Clear all looks at the queue every 100 ms of real time.
    await waitFor(() => expect(rows()).toHaveLength(0), { timeout: 5000 });
    expect(logText()).toContain("Cleared queue");
    expect(logText()).not.toContain("Queue not cleared");
  });
});

describe("other outcomes of the read", () => {
  it("reports in the log how many stored rows could not be read", async () => {
    mockBackend({
      load_ui_queue: () => [storedItem("a")],
      ui_queue_unread_rows: () => 2,
    });
    await renderPanel();

    expect(logText()).toContain("2 saved queue row(s) could not be read");
    expect(screen.queryByTestId("queue-load-error")).not.toBeInTheDocument();
  });

  it("works without an error outside the Tauri runtime", async () => {
    // `clearMocks` leaves an empty object behind; a plain browser has none.
    Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
    await renderPanel();
    await addUrl("https://example.com/new");

    expect(screen.queryByTestId("queue-load-error")).not.toBeInTheDocument();
    expect(rows()).toHaveLength(1);
    expect(screen.getByTestId("start-queue")).toBeEnabled();
  });
});

describe("card 91: the scenario of a record", () => {
  const withBrief = { ...settings, generateBrief: true, geminiApiKey: "test-key" };

  it.each([
    [true, "summary"],
    [false, "text"],
  ])("a new row takes it from the global switch (%s)", async (generateBrief, scenario) => {
    mockBackend({ load_ui_queue: () => [] });
    render(<QueuePanel settings={{ ...withBrief, generateBrief }} readinessComplete={true} />);
    await settle();
    await addUrl("https://example.com/new");
    await afterDebounce();

    expect(lastSaved()[0].scenario).toBe(scenario);
  });

  it("consent for a summary is asked by the rows, not by the switch", async () => {
    let asked: unknown;
    mockBackend({
      load_ui_queue: () => [{ ...storedItem("a"), scenario: "summary" }],
      pending_sends: (args) => {
        asked = args.summary;
        return [];
      },
      acquire_media_item: () => completed,
    });
    render(
      <QueuePanel
        settings={{ ...withBrief, generateBrief: false }}
        readinessComplete={true}
      />,
    );
    await settle();
    await click(screen.getByTestId("start-queue"));

    expect(asked).toBe(true);
  });

  it.each([
    [true, "summary"],
    [false, "text"],
  ])(
    "an old queue takes it from the switch once the settings are read (%s)",
    async (generateBrief, scenario) => {
      const done: QueueItem = {
        ...storedItem("b"),
        acquire: { status: "done", attempts: 1 },
        transcribe: { status: "done", attempts: 1 },
      };
      mockBackend({ load_ui_queue: () => [storedItem("a"), done] });
      // Until the settings are read, the panel holds the defaults.
      const view = render(
        <QueuePanel settings={settings} settingsReady={false} readinessComplete={false} />,
      );
      await settle();
      view.rerender(
        <QueuePanel
          settings={{ ...withBrief, generateBrief }}
          settingsReady={true}
          readinessComplete={true}
        />,
      );
      await afterDebounce();

      expect(lastSaved().map((it) => it.scenario)).toEqual([scenario, "text"]);
    },
  );

  it.each([
    // Card 206: the plaque and its privacy step are gone; the radio writes the mode, and
    // "confirmed" (the privacy step of the plaque) has no counterpart any more.
    ["turned on", false, true, "summary"],
    ["turned off", true, true, "text"],
  ])(
    "the radio, %s, changes the rows not started yet",
    async (_name, generateBrief, acknowledged, scenario) => {
      mockBackend({ load_ui_queue: () => [] });
      render(
        <QueuePanel
          settings={{ ...withBrief, generateBrief, briefProviderPrivacyAcknowledged: acknowledged }}
          readinessComplete={true}
          onPersistSettings={() => {}}
        />,
      );
      await settle();
      await addUrl("https://example.com/new");
      await click(screen.getByRole("radio", { name: generateBrief ? "Get text" : "Summary" }));
      await afterDebounce();

      expect(lastSaved()[0].scenario).toBe(scenario);
    },
  );
});

describe("card 91: the summary on a finished record", () => {
  const finished = (extra: Partial<QueueItem>): QueueItem => ({
    ...storedItem("a"),
    acquire: { status: "done", attempts: 1 },
    transcribe: { status: "done", attempts: 1 },
    transcriptPath: "C:\\Out\\a.txt",
    ...extra,
  });

  async function openFinished(extra: Partial<QueueItem>, geminiApiKey: string) {
    mockBackend({ load_ui_queue: () => [finished(extra)] });
    render(<QueuePanel settings={{ ...settings, geminiApiKey }} readinessComplete={true} />);
    await settle();
    openRecord();
    // A summary record first asks the disk whether it already has a summary.
    await settle();
  }

  afterEach(async () => {
    await i18n.changeLanguage("en");
  });

  it.each([
    ["en", "Choose a service for summaries"],
    ["ru", "Выберите сервис итогов"],
    ["uk", "Виберіть сервіс підсумків"],
  ])("says why there is no summary (%s)", async (language, text) => {
    await i18n.changeLanguage(language);
    await openFinished({ scenario: "summary", summaryIssue: "summaryNotConfigured" }, "");

    expect(screen.getByText(new RegExp(text))).toHaveTextContent("stored-a");
  });

  it.each([
    ["text", "test-key", true],
    ["text", "", false],
    ["summary", "", true],
  ] as const)("offers Brief (%s, key %j: %s)", async (scenario, key, shown) => {
    await openFinished({ scenario }, key);

    expect(screen.queryByRole("button", { name: "Make a summary" }) !== null).toBe(shown);
  });
});
