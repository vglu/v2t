/**
 * Card 219: on a clean computer "Get text" downloads what the run lacks and goes on into the run.
 * The real <App/> is rendered; only the Tauri transport is replaced.
 */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import App from "../../App";
import type { ComponentStatus } from "../../types/components";
import type { ModelStatus } from "../../types/models";
import { defaultAppSettings, type AppSettings, type DependencyReport } from "../../types/settings";

const MB = 1024 * 1024;

const absent = (name: string, mb: number): ComponentStatus => ({
  name,
  installed: null,
  previous: null,
  available: "1.0",
  updateAvailable: true,
  compatible: true,
  busy: false,
  source: null,
  activeVersion: null,
  error: null,
  sizeBytes: mb * MB,
  diskBytes: 0,
});

const model = (id: string, mb: number): ModelStatus => ({
  id,
  fileName: `ggml-${id}.bin`,
  state: "missing",
  bytesOnDisk: 0,
  sizeBytes: mb * MB,
  sizeMib: mb,
  minMemoryMb: 1000,
  purposeKey: "settings.models.purpose.fast_accurate",
  downloadable: true,
  isDefault: false,
  legacy2x: false,
});

let components: ComponentStatus[];
let models: ModelStatus[];
let deps: DependencyReport;
let settings: AppSettings;
let calls: Array<[string, Record<string, unknown>]>;
let fail: Record<string, unknown>;
let hang: string[];
let pending: Record<string, { resolve: (v: unknown) => void; reject: (e: unknown) => void }>;

function arrived(name: string) {
  components = components.map((c) =>
    c.name === name ? { ...c, source: "downloaded", installed: "1.0", updateAvailable: false } : c,
  );
  if (name === "ffmpeg") deps = { ...deps, ffmpegFound: true };
  if (name === "yt-dlp") deps = { ...deps, ytDlpFound: true };
  if (name === "whisper-cli") deps = { ...deps, whisperCliFound: true };
}

function mockBackend() {
  mockWindows("main");
  mockIPC(
    (cmd, raw) => {
      const args = (raw ?? {}) as Record<string, unknown>;
      calls.push([cmd, args]);
      const what = `${cmd}:${String(args.name ?? args.id ?? "")}`;
      if (what in fail) throw fail[what];
      if (hang.includes(what)) {
        return new Promise((resolve, reject) => {
          pending[what] = { resolve, reject };
        });
      }
      switch (cmd) {
        case "load_settings":
          return structuredClone(settings);
        case "check_dependencies":
          return structuredClone(deps);
        case "load_ui_queue_state":
          return { items: [], disk: {} };
        case "list_whisper_models":
        case "plugin:dialog|open":
          return "D:\\media";
        case "expand_media_paths":
          return {
            files: ["D:\\media\\a.mp4", "D:\\media\\b.mp4"],
            skippedNonMedia: [],
            emptyFolders: [],
            errors: [],
          };
        case "list_send_consents":
        case "pending_sends":
          return [];
        case "components_statuses":
          return structuredClone(components);
        case "models_statuses":
          return structuredClone(models);
        case "components_cancel":
        case "models_cancel":
          return true;
        case "components_update":
          arrived(String(args.name));
          return components.find((c) => c.name === args.name);
        case "models_install":
          models = models.map((m) => (m.id === args.id ? { ...m, state: "ready" as const } : m));
          if (args.id === "large-v3-turbo") deps = { ...deps, whisperModelReady: true };
          return models.find((m) => m.id === args.id);
        case "acquire_media_item":
          return new Promise(() => {});
        default:
          return null;
      }
    },
    { shouldMockEvents: true },
  );
}

async function settle() {
  await act(async () => {
    await new Promise((r) => setTimeout(r, 40));
  });
}
async function click(element: HTMLElement) {
  fireEvent.click(element);
  await settle();
}
async function start() {
  mockBackend();
  render(<App />);
  await settle();
}
async function typeLinks(...links: string[]) {
  fireEvent.change(screen.getByTestId("url-input"), { target: { value: links.join("\n") } });
  await settle();
}

const called = (cmd: string) => calls.filter(([c]) => c === cmd).map(([, a]) => a);
const downloaded = () => [
  ...called("components_update").map((a) => a.name),
  ...called("models_install").map((a) => a.id),
];
const runs = () => called("acquire_media_item").length;
const startButton = () => screen.getByTestId("start-queue");
const note = () => screen.getByTestId("fetch-note");

beforeEach(() => {
  vi.spyOn(window.navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Windows NT 10.0)");
  localStorage.clear();
  components = [
    absent("yt-dlp", 20),
    absent("deno", 40),
    absent("ffmpeg", 170),
    { ...absent("whisper-cli", 1), platformBuild: true },
  ];
  models = [model("large-v3-turbo", 800), model("silero-vad", 1)];
  deps = {
    ffmpegFound: false,
    ytDlpFound: false,
    whisperCliFound: false,
    whisperModelReady: false,
  } as DependencyReport;
  settings = {
    ...defaultAppSettings,
    outputDir: "C:\\Out",
    transcriptionMode: "localWhisper",
    whisperModel: "large-v3-turbo",
    onboardingCompleted: true,
    uiLanguage: "en",
  };
  calls = [];
  fail = {};
  hang = [];
  pending = {};
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  vi.restoreAllMocks();
});

describe("Get text on a computer with nothing installed", () => {
  it("says the size, downloads nothing before the press, then downloads and runs", async () => {
    await start();
    await typeLinks("https://example.com/a");
    expect(note()).toHaveTextContent("1032 MB");
    expect(downloaded()).toEqual([]);
    expect(runs()).toBe(0);

    await click(startButton());
    await settle();
    expect(downloaded()).toEqual([
      "yt-dlp",
      "deno",
      "ffmpeg",
      "whisper-cli",
      "large-v3-turbo",
      "silero-vad",
    ]);
    expect(runs()).toBe(1);
  });

  it("shows what is being downloaded, and a cancel stops it without a run", async () => {
    hang = ["components_update:ffmpeg"];
    await start();
    await typeLinks("https://example.com/a");
    await click(startButton());
    expect(note()).toHaveTextContent("Downloading 1032 MB");
    expect(screen.queryByTestId("start-queue")).toBeNull();

    await click(within(note()).getByRole("button", { name: "Cancel download" }));
    await act(async () =>
      pending["components_update:ffmpeg"].reject({ code: "cancelled", message: "" }),
    );
    await settle();
    expect(called("components_cancel")).toEqual([{ name: "ffmpeg" }]);
    expect(downloaded()).toEqual(["yt-dlp", "deno", "ffmpeg"]);
    expect(runs()).toBe(0);
    expect(startButton()).toBeEnabled();
  });

  it("says why a download failed, does not run, and can be pressed again", async () => {
    fail = { "components_update:whisper-cli": { code: "network", message: "" } };
    await start();
    await typeLinks("https://example.com/a");
    await click(startButton());
    await settle();
    expect(runs()).toBe(0);
    expect(screen.getByTestId("fetch-failed")).toBeInTheDocument();

    fail = {};
    await click(startButton());
    await settle();
    expect(runs()).toBe(1);
  });

  it("runs though an extra could not be downloaded", async () => {
    fail = { "components_update:deno": { code: "network", message: "" } };
    await start();
    await typeLinks("https://example.com/a");
    await click(startButton());
    await settle();
    expect(runs()).toBe(1);
  });

  it("leaves a path of one's own alone", async () => {
    settings = { ...settings, whisperCliPath: "C:\\own\\whisper-cli.exe" };
    deps = { ...deps, whisperCliFound: true };
    components = components.map((c) =>
      c.name === "whisper-cli" ? { ...c, source: "manual" as const } : c,
    );
    await start();
    await typeLinks("https://example.com/a");
    await click(startButton());
    await settle();
    expect(downloaded()).not.toContain("whisper-cli");
    expect(runs()).toBe(1);
  });

  it("asks for the folder first and offers no download until then", async () => {
    settings = { ...settings, outputDir: "" };
    await start();
    await typeLinks("https://example.com/a");
    expect(screen.queryByTestId("fetch-note")).toBeNull();
    expect(screen.getByTestId("not-ready")).toHaveTextContent("No folder is chosen");
  });

  it("downloads from the start button of a job too, and for files no link tools", async () => {
    await start();
    await click(screen.getByRole("button", { name: "Choose folder…" }));
    expect(screen.getByTestId("queue-row")).toBeInTheDocument();
    const job = await screen.findByTestId("job-screen");
    expect(downloaded()).toEqual([]);
    await click(within(job).getByTestId("job-start"));
    await settle();
    expect(downloaded()).toEqual(["ffmpeg", "whisper-cli", "large-v3-turbo", "silero-vad"]);
    expect(runs()).toBeGreaterThan(0);
  });

  const speechVadMissing = () => {
    components = components.map((c) => ({ ...c, source: "downloaded" as const, updateAvailable: false }));
    models = models.map((m) => (m.id === "silero-vad" ? m : { ...m, state: "ready" as const }));
    deps = { ffmpegFound: true, ytDlpFound: true, whisperCliFound: true, whisperModelReady: true } as DependencyReport;
  };

  it("brings the speech finding pack alone when a cancel left it out", async () => {
    speechVadMissing();
    hang = ["models_install:silero-vad"];
    await start();
    await typeLinks("https://example.com/a");
    await click(startButton());
    await click(within(note()).getByRole("button", { name: "Cancel download" }));
    await act(async () =>
      pending["models_install:silero-vad"].reject({ key: "settings.models.error.cancelled", message: "" }),
    );
    await settle();
    expect(runs()).toBe(0);

    hang = [];
    calls = [];
    await click(startButton());
    await settle();
    expect(downloaded()).toEqual(["silero-vad"]);
    expect(runs()).toBe(1);
  });

  it.each([
    ["network", /Check the internet and press “Get text” again\./],
    ["no_space", /Free some room and press “Get text” again\./],
    ["probe_failed", /Press “Get text” to try again\./],
  ])("says a failed download (%s) once and names the button that is there", async (code, words) => {
    fail = { "components_update:whisper-cli": { code, message: "" } };
    await start();
    await typeLinks("https://example.com/a");
    await click(startButton());
    await settle();
    const failed = screen.getByTestId("fetch-failed");
    expect(failed).toHaveTextContent(words);
    expect(failed).not.toHaveTextContent("Retry");
    expect(startButton()).toHaveTextContent("Get text");
  });

  it("shows how much of the sum has arrived", async () => {
    hang = ["models_install:large-v3-turbo"];
    await start();
    await typeLinks("https://example.com/a");
    await click(startButton());
    models = models.map((m) =>
      m.id === "large-v3-turbo" ? { ...m, state: "partial" as const, bytesOnDisk: 400 * MB } : m,
    );
    // The size on the disk is looked at every 700 ms.
    await act(async () => {
      await new Promise((r) => setTimeout(r, 900));
    });
    // 20 + 40 + 170 + 1 of the parts that are done, and 400 of the model.
    expect(note()).toHaveTextContent("631 of 1032 MB");
    expect(within(note()).getByRole("progressbar")).toHaveAttribute("value", String(631 * MB));
  });
});
