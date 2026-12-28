/**
 * Card 115: the section of components on the settings screen. The real <App/> is rendered and only
 * the Tauri transport is replaced.
 */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, renderHook, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import App from "../../App";
import { useComponents } from "../../lib/useComponents";
import enReadiness from "../../locales/en/readiness.json";
import enShell from "../../locales/en/shell.json";
import readiness from "../../locales/en/readiness.json";
import en from "../../locales/en/settings.json";
import ru from "../../locales/ru/settings.json";
import uk from "../../locales/uk/settings.json";
import type { ComponentStatus } from "../../types/components";
import type { ModelStatus } from "../../types/models";
import { defaultAppSettings, type AppSettings, type DependencyReport } from "../../types/settings";

type Words = Record<string, string>;
const words = (en as unknown as { components: Record<string, Words> & Words }).components;
const names = readiness.component_name;
const say = (text: string, values: Record<string, string | number>) =>
  Object.entries(values).reduce((out, [k, v]) => out.replace(`{{${k}}}`, String(v)), text);

const MB = 1024 * 1024;

const component = (name: string, more: Partial<ComponentStatus> = {}): ComponentStatus => ({
  name,
  installed: "1.0",
  previous: null,
  available: "1.0",
  updateAvailable: false,
  compatible: true,
  busy: false,
  source: "downloaded",
  activeVersion: "1.0",
  error: null,
  sizeBytes: 10 * MB,
  diskBytes: 20 * MB,
  ...more,
});
const absent = (name: string, size = 10) =>
  component(name, {
    installed: null,
    source: null,
    activeVersion: null,
    updateAvailable: true,
    sizeBytes: size * MB,
    diskBytes: 0,
  });

const model = (id: string, more: Partial<ModelStatus> = {}): ModelStatus => ({
  id,
  fileName: `ggml-${id}.bin`,
  state: "missing",
  bytesOnDisk: 0,
  sizeBytes: 100 * MB,
  sizeMib: 100,
  minMemoryMb: 1000,
  purposeKey: "settings.models.purpose.fast_accurate",
  downloadable: true,
  isDefault: id === "large-v3-turbo",
  legacy2x: false,
  ...more,
});
const ready = { state: "ready" as const, bytesOnDisk: 100 * MB };

type World = {
  components: ComponentStatus[];
  models: ModelStatus[];
  deps: DependencyReport;
  settings: AppSettings;
  queue: unknown[];
  calls: Array<[string, Record<string, unknown>]>;
  /** What a command throws. */
  fail: Record<string, unknown>;
  hang: string[];
  hint: string | null;
  /** What hangs, by `command:name-or-id`, to be answered by the test. */
  pending: Record<string, { resolve: (v: unknown) => void; reject: (e: unknown) => void }>;
  cancelAnswer: boolean;
  /** `models_statuses` answers only when the test says so. */
  slowModels: boolean;
  slow: Array<(v: unknown) => void>;
};
let world: World;

const allFound: DependencyReport = {
  ffmpegFound: true,
  ytDlpFound: true,
  whisperCliFound: true,
  whisperModelReady: true,
} as DependencyReport;

function mockBackend() {
  mockWindows("main");
  mockIPC(
    (cmd, raw) => {
      const args = (raw ?? {}) as Record<string, unknown>;
      world.calls.push([cmd, args]);
      if (cmd in world.fail) throw world.fail[cmd];
      if (world.hang.includes(cmd)) {
        return new Promise((resolve, reject) => {
          world.pending[`${cmd}:${String(args.name ?? args.id ?? "")}`] = { resolve, reject };
        });
      }
      switch (cmd) {
        case "load_settings":
          return structuredClone(world.settings);
        case "save_settings":
          world.settings = structuredClone((args as { settings: AppSettings }).settings);
          return null;
        case "check_dependencies":
          return structuredClone(world.deps);
        case "load_ui_queue_state":
          return { items: world.queue, disk: {} };
        case "list_whisper_models":
        case "list_send_consents":
        case "pending_sends":
          return [];
        case "components_statuses":
          return structuredClone(world.components);
        case "models_statuses":
          if (world.slowModels) return new Promise((resolve) => world.slow.push(resolve));
          return structuredClone(world.models);
        case "components_cancel":
        case "models_cancel":
          return world.cancelAnswer;
        case "models_remove": {
          const gone = model(String(args.id));
          world.models = world.models.map((m) => (m.id === args.id ? gone : m));
          return gone;
        }
        case "models_language_hint":
          return world.hint;
        case "models_memory_advice":
          return {
            fits: false,
            suggested: { id: "small", minMemoryMb: 900, purposeKey: "settings.models.purpose.light" },
            best: null,
          };
        case "components_update": {
          const done = component(String(args.name));
          world.components = world.components.map((c) => (c.name === args.name ? done : c));
          if (args.name === "ffmpeg") world.deps = { ...world.deps, ffmpegFound: true };
          if (args.name === "yt-dlp") world.deps = { ...world.deps, ytDlpFound: true };
          if (String(args.name).startsWith("whisper-cli")) world.deps = { ...world.deps, whisperCliFound: true };
          return done;
        }
        case "components_remove": {
          const gone = absent(String(args.name));
          const next = { ...gone, optional: true };
          world.components = world.components.map((c) => (c.name === args.name ? next : c));
          return next;
        }
        case "components_check":
          return world.components.find((c) => c.name === args.name);
        case "models_install": {
          const done = model(String(args.id), ready);
          world.models = world.models.map((m) => (m.id === args.id ? done : m));
          world.deps = { ...world.deps, whisperModelReady: true };
          return done;
        }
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
    await new Promise((r) => setTimeout(r, 30));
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
async function openSection() {
  await start();
  await click(screen.getByTestId("open-components"));
}

const section = () => screen.getByTestId("settings-components");
const row = (id: string) => within(section()).getByTestId(`component-${id}`);
const button = (id: string, action: string) =>
  within(row(id)).getByRole("button", { name: new RegExp(`^${words.action[action as never]}`) });
const noButton = (id: string, action: string) =>
  expect(
    within(row(id)).queryByRole("button", { name: new RegExp(`^${words.action[action as never]}`) }),
  ).not.toBeInTheDocument();
const called = (cmd: string) => world.calls.filter(([c]) => c === cmd).map(([, a]) => a);

beforeEach(() => {
  vi.spyOn(window.navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Windows NT 10.0)");
  localStorage.clear();
  world = {
    components: [component("yt-dlp"), component("deno"), component("ffmpeg")],
    models: [model("large-v3-turbo", ready), model("small"), model("silero-vad", ready)],
    deps: allFound,
    settings: {
      ...defaultAppSettings,
      outputDir: "C:\\Out",
      transcriptionMode: "localWhisper",
      whisperModel: "large-v3-turbo",
      onboardingCompleted: true,
      uiLanguage: "en",
    },
    queue: [],
    calls: [],
    fail: {},
    hang: [],
    hint: null,
    pending: {},
    cancelAnswer: true,
    slowModels: false,
    slow: [],
  };
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  vi.restoreAllMocks();
});

describe("every state of a component has words and an action", () => {
  it.each([
    ["ready", component("ffmpeg"), "check"],
    ["missing", absent("ffmpeg"), "download"],
    ["update", component("ffmpeg", { updateAvailable: true, available: "2.0" }), "update"],
    ["damaged", component("ffmpeg", { error: "pointer is damaged" }), "redownload"],
    ["manual", component("ffmpeg", { source: "manual", activeVersion: null }), "change_path"],
    ["busy", component("ffmpeg", { busy: true }), "cancel"],
    ["incompatible", { ...absent("ffmpeg"), compatible: false }, "check"],
  ])("%s", async (state, status, action) => {
    world.components = [status];
    await openSection();
    expect(row("ffmpeg")).toHaveTextContent(words.state[state as never]);
    expect(button("ffmpeg", action)).toBeInTheDocument();
  });

  it("says that the program for speech cannot be downloaded in this build", async () => {
    world.deps = { ...allFound, whisperCliFound: false };
    await openSection();
    expect(row("whisper-cli")).toHaveTextContent(words.state.unavailable);
    noButton("whisper-cli", "download");
  });

  it("shows version, space taken and the technical name as a note", async () => {
    await openSection();
    const ffmpeg = row("ffmpeg");
    expect(ffmpeg).toHaveTextContent(names.ffmpeg);
    expect(ffmpeg).toHaveTextContent("ffprobe");
    expect(ffmpeg).toHaveTextContent("1.0");
    expect(ffmpeg).toHaveTextContent("20 ");
  });

  it("offers going back to a named version, and asks before doing it", async () => {
    world.components = [component("ffmpeg", { previous: "0.9" }), component("deno")];
    await openSection();
    noButton("deno", "rollback");
    expect(button("ffmpeg", "rollback")).toHaveTextContent("0.9");
    await click(button("ffmpeg", "rollback"));
    expect(called("components_rollback")).toEqual([]);
    await click(button("ffmpeg", "confirm_rollback"));
    expect(called("components_rollback")).toEqual([{ name: "ffmpeg" }]);
  });

  it("does not say that an absent component was checked", async () => {
    world.components = [{ ...absent("ffmpeg"), compatible: false }];
    await openSection();
    await click(button("ffmpeg", "check"));
    expect(row("ffmpeg")).not.toHaveTextContent(words.checked);
    expect(row("ffmpeg")).toHaveTextContent(words.checked_absent);
    expect(row("ffmpeg")).not.toHaveTextContent(say(words.last_check, { time: "" }));
  });

  it("shows no download size for what is installed, only what it takes on the disk", async () => {
    await openSection();
    expect(row("ffmpeg")).not.toHaveTextContent(say(words.size, { size: "10 MB" }));
    expect(row("ffmpeg")).toHaveTextContent(say(words.on_disk, { size: "20 MB" }));
    cleanup();
    clearMocks();
    world.components = [absent("ffmpeg")];
    await openSection();
    expect(row("ffmpeg")).toHaveTextContent(say(words.size, { size: "10 MB" }));
  });

  it("says that Deno is only for YouTube and where a download comes from", async () => {
    world.components = [component("deno"), absent("ffmpeg")];
    world.components[1].sourceHost = "github.com";
    await openSection();
    expect(row("deno")).toHaveTextContent(words.only_youtube);
    expect(row("ffmpeg")).toHaveTextContent(say(words.source, { host: "github.com" }));
  });

  it("shows where it is installed, opens the folder and offers a path of one's own", async () => {
    world.components = [component("ffmpeg", { path: "C:\\data\\ffmpeg.exe" })];
    await openSection();
    expect(row("ffmpeg")).toHaveTextContent("C:\\data\\ffmpeg.exe");
    await click(button("ffmpeg", "open_folder"));
    expect(JSON.stringify(called("plugin:opener|reveal_item_in_dir"))).toContain("ffmpeg.exe");
    await click(button("ffmpeg", "own_path"));
    expect(document.querySelector('[data-setting="ffmpegPath"]')?.contains(document.activeElement)).toBe(true);
  });

  it("remembers when a component was checked", async () => {
    await openSection();
    await click(button("ffmpeg", "check"));
    expect(row("ffmpeg")).toHaveTextContent(words.last_check.split("{{")[0]);
  });

  it("deletes a model only after a yes", async () => {
    await openSection();
    await click(button("large-v3-turbo", "remove"));
    expect(called("models_remove")).toEqual([]);
    await click(button("large-v3-turbo", "confirm_remove"));
    expect(called("models_remove")).toEqual([{ id: "large-v3-turbo" }]);
  });

  // Card 156: what the person added by a button is removed by a button.
  it("installs and deletes the component of the speakers", async () => {
    world.components = [...world.components, { ...absent("speakers", 66 * MB), optional: true }];
    await openSection();
    expect(row("speakers")).toHaveTextContent("Speaker separation");
    noButton("speakers", "remove");
    await click(button("speakers", "download"));
    expect(called("components_update")).toEqual([{ name: "speakers" }]);
    // The answer of the mock is the component without the flag: put it back.
    world.components = world.components.map((c) =>
      c.name === "speakers" ? { ...c, optional: true } : c,
    );
    await click(button("speakers", "check"));
    noButton("ffmpeg", "remove");
    await click(button("speakers", "remove"));
    expect(called("components_remove")).toEqual([]);
    await click(button("speakers", "confirm_remove"));
    expect(called("components_remove")).toEqual([{ name: "speakers" }]);
    expect(button("speakers", "download")).toBeInTheDocument();
  });

  it("says for a model that is not here that choosing it does not download it", async () => {
    await openSection();
    expect(row("small")).toHaveTextContent(words.model.choose_hint);
    expect(row("large-v3-turbo")).not.toHaveTextContent(words.model.choose_hint);
  });

  it("does not speak of the speech finder as of a model", async () => {
    world.settings.uiLanguage = "ru";
    world.models = [model("large-v3-turbo", ready), model("silero-vad")];
    await openSection();
    const state = row("silero-vad").querySelector(".component-state");
    expect(state).toHaveTextContent(
      (ru as unknown as { components: { state: Words } }).components.state.missing,
    );
  });

  it("checks a component and says so", async () => {
    await openSection();
    await click(button("ffmpeg", "check"));
    expect(called("components_check")).toEqual([{ name: "ffmpeg" }]);
    expect(row("ffmpeg")).toHaveTextContent(words.checked);
  });

  it("updates every component that has an update, and only those", async () => {
    world.components = [
      component("yt-dlp", { updateAvailable: true }),
      component("deno"),
      component("ffmpeg", { updateAvailable: true }),
    ];
    await openSection();
    await click(within(section()).getByRole("button", { name: words.action.update_all }));
    expect(called("components_update").map((a) => a.name)).toEqual(["yt-dlp", "ffmpeg"]);
  });

  it("replaces a damaged model only when asked", async () => {
    world.models = [model("large-v3-turbo", { state: "damaged", bytesOnDisk: 5 })];
    await openSection();
    expect(called("models_install")).toEqual([]);
    await click(button("large-v3-turbo", "redownload"));
    expect(called("models_install")).toEqual([{ id: "large-v3-turbo", redownload: true }]);
  });
});

describe("a download that runs", () => {
  it("shows progress in a live region and can be cancelled", async () => {
    world.models = [model("large-v3-turbo"), model("silero-vad", ready)];
    world.hang = ["models_install"];
    await openSection();
    await click(button("large-v3-turbo", "download"));
    expect(within(row("large-v3-turbo")).getByRole("progressbar")).toBeInTheDocument();
    expect(within(section()).getByTestId("components-live")).toHaveAttribute("aria-live", "polite");
    expect(within(section()).getByTestId("components-live")).not.toBeEmptyDOMElement();
    await click(button("large-v3-turbo", "cancel"));
    expect(called("models_cancel")).toEqual([{ id: "large-v3-turbo" }]);
  });

  it("cancels a component by its name", async () => {
    world.components = [absent("ffmpeg")];
    world.hang = ["components_update"];
    await openSection();
    await click(button("ffmpeg", "download"));
    await click(button("ffmpeg", "cancel"));
    expect(called("components_cancel")).toEqual([{ name: "ffmpeg" }]);
  });
});

describe("while a task runs", () => {
  it("does not offer an update and says why in the open", async () => {
    world.components = [component("ffmpeg", { updateAvailable: true, previous: "0.9" })];
    world.queue = [
      {
        id: "one",
        kind: "file",
        source: "D:\\a.mp4",
        displayLabel: "a",
        language: null,
        acquire: { status: "pending", attempts: 0 },
        transcribe: { status: "pending", attempts: 0 },
      },
    ];
    await start();
    await click(screen.getByTestId("start-queue"));
    await click(screen.getByTestId("open-components"));

    expect(within(section()).getByText(words.task_running)).toBeVisible();
    expect(button("ffmpeg", "update")).toBeDisabled();
    expect(button("ffmpeg", "rollback")).toBeDisabled();
    expect(button("ffmpeg", "update")).toHaveAccessibleDescription(words.task_running);
    expect(within(section()).getByRole("button", { name: words.action.update_all })).toBeDisabled();
  });

  it("holds back Retry, a new copy and the main button, and leaves a damaged model out", async () => {
    world.components = [component("ffmpeg", { updateAvailable: true }), absent("deno")];
    world.models = [model("large-v3-turbo", { state: "damaged", bytesOnDisk: 5 * MB })];
    world.fail = { components_update: { code: "network", message: "" } };
    world.queue = [
      {
        id: "one",
        kind: "file",
        source: "D:\\a.mp4",
        displayLabel: "a",
        language: null,
        acquire: { status: "pending", attempts: 0 },
        transcribe: { status: "pending", attempts: 0 },
      },
    ];
    await openSection();
    await click(button("ffmpeg", "update"));
    await click(screen.getByTestId("components-back"));
    await click(screen.getByTestId("start-queue"));
    await click(screen.getByTestId("open-components"));

    expect(button("ffmpeg", "retry")).toBeDisabled();
    expect(button("large-v3-turbo", "redownload")).toBeDisabled();
    const main = within(section()).getByRole("button", { name: say(words.download_needed, { size: 10 }) });
    expect(main).toBeDisabled();
    expect(main).toHaveAccessibleDescription(words.task_running);
  });
});

describe("a failure says what to do next, and that the old version still works", () => {
  const view = (code: string, more: object = {}) => ({ code, message: "raw words", ...more });

  it.each([
    ["checksum", view("checksum"), words.error.checksum],
    ["network", view("network"), words.error.network],
    ["probe_failed", view("probe_failed"), words.error.probe_failed],
  ])("%s", async (_code, thrown, text) => {
    world.components = [component("ffmpeg", { updateAvailable: true })];
    world.fail = { components_update: thrown };
    await openSection();
    await click(button("ffmpeg", "update"));
    const alert = within(row("ffmpeg")).getByRole("alert");
    expect(alert).toHaveTextContent(text);
    expect(alert).toHaveTextContent(words.error.previous_works);
    expect(alert).not.toHaveTextContent("raw words");
    expect(button("ffmpeg", "retry")).toBeInTheDocument();
  });

  it("no_space names the disk, says nothing must be done, and only offers to close", async () => {
    world.components = [component("ffmpeg", { updateAvailable: true })];
    world.fail = { components_update: view("no_space", { neededMb: 540, freeMb: 12, place: "C:" }) };
    await openSection();
    await click(button("ffmpeg", "update"));
    const alert = within(row("ffmpeg")).getByRole("alert");
    expect(alert).toHaveTextContent(say(words.error.no_space, { needed: 540, free: 12, place: "C:" }));
    expect(alert).toHaveTextContent(words.error.nothing_to_do);
    noButton("ffmpeg", "retry");
    await click(button("ffmpeg", "close"));
    expect(within(row("ffmpeg")).queryByRole("alert")).not.toBeInTheDocument();
  });

  it("has four different texts", () => {
    const { checksum, network, no_space, probe_failed } = words.error;
    expect(new Set([checksum, network, no_space, probe_failed]).size).toBe(4);
  });

  it("does not claim an old version where there was none", async () => {
    world.components = [absent("ffmpeg")];
    world.fail = { components_update: view("network") };
    await openSection();
    await click(button("ffmpeg", "download"));
    expect(within(row("ffmpeg")).getByRole("alert")).not.toHaveTextContent(words.error.previous_works);
  });

  it("reads the code of a model failure from its key", async () => {
    world.models = [model("large-v3-turbo")];
    world.fail = {
      models_install: {
        key: "settings.models.error.no_space",
        message: "x",
        neededMb: 90,
        freeMb: 3,
        place: "D:",
      },
    };
    await openSection();
    await click(button("large-v3-turbo", "download"));
    expect(within(row("large-v3-turbo")).getByRole("alert")).toHaveTextContent(
      say(words.error.no_space_model, { needed: 90, free: 3, place: "D:" }),
    );
  });

  it.each(["damaged", "not_downloadable", "too_large"] as const)(
    "says its own words for the model failure %s",
    async (code) => {
      world.models = [model("large-v3-turbo")];
      world.fail = { models_install: { key: `settings.models.error.${code}`, message: "x" } };
      await openSection();
      await click(button("large-v3-turbo", "download"));
      expect(within(row("large-v3-turbo")).getByRole("alert")).toHaveTextContent(
        (en as unknown as { models: { error: Words } }).models.error[code],
      );
    },
  );

  it("does not call unreadable settings a file that could not be written", async () => {
    world.fail = { components_statuses: view("settings") };
    await openSection();
    expect(within(section()).getByRole("alert")).toHaveTextContent(words.load_failed_settings);
  });
});

describe("the first download", () => {
  const lite = () => {
    world.components = [absent("yt-dlp", 20), absent("deno", 40), absent("ffmpeg", 170)];
    world.models = [model("large-v3-turbo", { sizeBytes: 1000 * MB }), model("silero-vad")];
    world.deps = { ...allFound, ffmpegFound: false, ytDlpFound: false, whisperModelReady: false };
    world.queue = [
      {
        id: "one",
        kind: "file",
        source: "D:\\a.mp4",
        displayLabel: "a",
        language: null,
        acquire: { status: "pending", attempts: 0 },
        transcribe: { status: "pending", attempts: 0 },
      },
    ];
  };

  it("names the sum of what is missing on one button", async () => {
    lite();
    await openSection();
    expect(
      within(section()).getByRole("button", { name: say(words.download_needed, { size: 1230 }) }),
    ).toBeInTheDocument();
  });

  // Card 219: the press of "Get text" brings what is missing by itself.
  it("Lite: from opening the program to a run in one action", async () => {
    lite();
    await start();
    await click(screen.getByTestId("start-queue"));
    await settle();
    // A file needs nothing that fetches links; the pack that finds speech comes with the model.
    expect(called("components_update").map((a) => a.name)).toEqual(["ffmpeg"]);
    expect(called("models_install").map((a) => a.id)).toEqual(["large-v3-turbo", "silero-vad"]);
    // The run began by itself: the text is on its way.
    expect(called("acquire_media_item")).toHaveLength(1);
    expect(screen.queryByTestId("components-screen")).not.toBeInTheDocument();
  });

  it("from the section of components one press downloads and the run starts by itself", async () => {
    lite();
    await openSection();
    await click(within(section()).getByRole("button", { name: say(words.download_needed, { size: 1230 }) }));
    await settle();
    expect(screen.queryByTestId("components-screen")).not.toBeInTheDocument();
    expect(called("acquire_media_item")).toHaveLength(1);
  });

  it("does not download anything without a press", async () => {
    lite();
    await openSection();
    expect(called("components_update")).toEqual([]);
    expect(called("models_install")).toEqual([]);
  });

  const needed = (size: number) =>
    within(section()).queryByRole("button", { name: say(words.download_needed, { size }) });

  // QA2: of a cut download only the rest is counted, of a damaged file all of it.
  it.each([
    ["partial", 830],
    ["damaged", 1230],
  ] as const)("counts a %s model in the sum", async (state, sum) => {
    lite();
    world.models = [
      model("large-v3-turbo", { state, sizeBytes: 1000 * MB, bytesOnDisk: 400 * MB }),
      model("silero-vad"),
    ];
    await openSection();
    expect(needed(sum)).toBeInTheDocument();
  });

  it("says how much of the sum is the model", async () => {
    lite();
    await openSection();
    expect(section()).toHaveTextContent(say(words.breakdown, { size: 1000 }));
  });

  // F3: a request that cannot be met is told and dropped, it never starts later by itself.
  it("does not start the queue later when something is still missing", async () => {
    lite();
    world.deps = { ...world.deps, whisperCliFound: false };
    await openSection();
    await click(needed(1230)!);
    await settle();
    expect(called("acquire_media_item")).toEqual([]);
    expect(screen.getByTestId("components-screen")).toBeInTheDocument();
    expect(section()).toHaveTextContent(words.lack.whisper);
    world.deps = { ...world.deps, whisperCliFound: true };
    await click(within(section()).getAllByRole("radio").find((r) => (r as HTMLInputElement).value === "silero-vad") ?? within(section()).getAllByRole("radio")[0]);
    await click(screen.getByTestId("components-back"));
    await settle();
    expect(called("acquire_media_item")).toEqual([]);
  });
});

// ADR 0006: whisper-cli is a component of the manifest (CPU, Vulkan on Windows; macOS builds).
describe("whisper-cli from the manifest", () => {
  const withWhisper = () => {
    world.components = [
      absent("yt-dlp", 20),
      absent("deno", 40),
      absent("ffmpeg", 170),
      absent("whisper-cli", 2),
      absent("whisper-cli-vulkan", 13),
    ];
    world.models = [model("large-v3-turbo", { sizeBytes: 1000 * MB }), model("silero-vad")];
    world.deps = { ...allFound, ffmpegFound: false, ytDlpFound: false, whisperCliFound: false, whisperModelReady: false };
  };
  const needed = (size: number) =>
    within(section()).queryByRole("button", { name: say(words.download_needed, { size }) });

  it("installs whisper-cli with one press, and the row says it is ready", async () => {
    withWhisper();
    await openSection();
    expect(row("whisper-cli")).toHaveTextContent(words.state.missing);
    expect(row("whisper-cli")).toHaveTextContent(names["whisper-cli"]);
    await click(button("whisper-cli", "download"));
    await settle();
    expect(called("components_update").map((a) => a.name)).toEqual(["whisper-cli"]);
    expect(row("whisper-cli")).toHaveTextContent(words.state.ready);
  });

  it("offers the Vulkan build as a download of its own", async () => {
    withWhisper();
    await openSection();
    expect(row("whisper-cli-vulkan")).toHaveTextContent(names["whisper-cli-vulkan"]);
    await click(button("whisper-cli-vulkan", "download"));
    await settle();
    expect(called("components_update").map((a) => a.name)).toEqual(["whisper-cli-vulkan"]);
  });

  it("counts whisper-cli in the first download, and the Vulkan build only when Vulkan is chosen", async () => {
    withWhisper();
    await openSection();
    expect(needed(20 + 40 + 170 + 2 + 1000)).toBeInTheDocument();
    cleanup();
    world.settings = { ...world.settings, whisperAcceleration: "vulkan" };
    await openSection();
    expect(needed(20 + 40 + 170 + 2 + 13 + 1000)).toBeInTheDocument();
  });

  it("does not count the program for speech when the text comes from an online service", async () => {
    withWhisper();
    world.settings = { ...world.settings, transcriptionMode: "httpApi" as AppSettings["transcriptionMode"] };
    await openSection();
    expect(needed(20 + 40 + 170)).toBeInTheDocument();
  });

  it("on macOS offers the build for the Mac, and the Windows programs stay unavailable", async () => {
    vi.spyOn(window.navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Macintosh; Intel Mac OS X 14_0)");
    withWhisper();
    world.components = [absent("ffmpeg", 170), { ...absent("whisper-cli", 2), platformBuild: true }];
    await openSection();
    expect(row("whisper-cli")).toHaveTextContent(words.state.missing);
    expect(button("whisper-cli", "download")).toBeInTheDocument();
    expect(row("ffmpeg")).toHaveTextContent(words.state.unavailable);
  });
});

describe("operations that run together", () => {
  const live = () => within(section()).getByTestId("components-live");
  const finish = async (key: string, value: unknown = null) => {
    await act(async () => world.pending[key].resolve(value));
    await settle();
  };

  it("asks the engine once for a thing that already runs and keeps its progress", async () => {
    mockBackend();
    world.hang = ["components_update"];
    const { result } = renderHook(() => useComponents(() => {}));
    await act(async () => {
      void result.current.update("ffmpeg");
      void result.current.update("ffmpeg");
    });
    expect(called("components_update")).toHaveLength(1);
    expect(result.current.running["component:ffmpeg"]).toBe("download");
  });

  it("does not offer to update all while anything runs", async () => {
    world.components = [component("ffmpeg", { updateAvailable: true })];
    world.models = [model("large-v3-turbo")];
    world.hang = ["models_install"];
    await openSection();
    await click(button("large-v3-turbo", "download"));
    expect(within(section()).getByRole("button", { name: words.action.update_all })).toBeDisabled();
  });

  it("does not ask for statuses again before the answer came", async () => {
    world.models = [model("large-v3-turbo")];
    world.hang = ["models_install"];
    await openSection();
    world.slowModels = true;
    const before = called("models_statuses").length;
    await click(button("large-v3-turbo", "download"));
    await act(async () => new Promise((r) => setTimeout(r, 2300)));
    expect(called("models_statuses").length - before).toBe(1);
  });

  it("drops a late answer of a look that a newer read has replaced", async () => {
    world.models = [model("large-v3-turbo")];
    world.hang = ["models_install"];
    await openSection();
    await click(button("large-v3-turbo", "download"));
    world.slowModels = true;
    await act(async () => new Promise((r) => setTimeout(r, 900)));
    const late = world.slow.shift()!;
    world.slowModels = false;
    world.models = [model("large-v3-turbo", ready)];
    await finish("models_install:large-v3-turbo");
    await act(async () => late([model("large-v3-turbo")]));
    await settle();
    expect(row("large-v3-turbo").querySelector(".component-state")).toHaveClass("component-state--ok");
  });

  it("a cancel ends only its own download, not the batch beside it", async () => {
    world.components = [absent("ffmpeg")];
    world.models = [model("large-v3-turbo"), model("small")];
    world.hang = ["components_update", "models_install"];
    await openSection();
    await click(within(section()).getByRole("button", { name: say(words.download_needed, { size: 110 }) }));
    await click(button("small", "download"));
    await click(button("small", "cancel"));
    await act(async () =>
      world.pending["models_install:small"].reject({ key: "settings.models.error.cancelled", message: "" }),
    );
    await finish("components_update:ffmpeg");
    expect(called("models_install").map((a) => a.id)).toEqual(["small", "large-v3-turbo"]);
  });

  it("says when the engine could not cancel", async () => {
    world.components = [absent("ffmpeg")];
    world.hang = ["components_update"];
    world.cancelAnswer = false;
    await openSection();
    await click(button("ffmpeg", "download"));
    await click(button("ffmpeg", "cancel"));
    expect(row("ffmpeg")).toHaveTextContent(words.cancel_failed);
  });

  it("moves the focus to Cancel, and back to the row's button at the end", async () => {
    world.components = [absent("ffmpeg")];
    world.hang = ["components_update"];
    await openSection();
    button("ffmpeg", "download").focus();
    await click(button("ffmpeg", "download"));
    expect(document.activeElement).toBe(button("ffmpeg", "cancel"));
    world.components = [component("ffmpeg")];
    await finish("components_update:ffmpeg");
    // The row's own buttons are in the closed "Details" now: the focus lands on its summary.
    expect(document.activeElement).toBe(
      within(screen.getByTestId("component-ffmpeg")).getByText("Details"),
    );
  });

  it("announces that a download is done", async () => {
    world.components = [absent("ffmpeg")];
    await openSection();
    await click(button("ffmpeg", "download"));
    expect(live()).toHaveTextContent(say(words.done, { name: names.ffmpeg }));
  });

  it("explains a main button that cannot be pressed", async () => {
    world.components = [absent("ffmpeg")];
    world.hang = ["components_update"];
    await openSection();
    const main = within(section()).getByRole("button", { name: say(words.download_needed, { size: 10 }) });
    await click(main);
    expect(main).toBeDisabled();
    expect(main).toHaveAccessibleDescription(words.needed_running);
  });

  it("says that the list is being read before the first answer", async () => {
    world.hang = ["components_statuses"];
    await openSection();
    expect(section()).toHaveTextContent(words.loading);
  });

  it("says how much of a model has arrived", async () => {
    world.models = [model("large-v3-turbo", { state: "partial", bytesOnDisk: 40 * MB })];
    world.hang = ["models_install"];
    await openSection();
    await click(button("large-v3-turbo", "download"));
    expect(row("large-v3-turbo")).toHaveTextContent(say(words.downloaded_of, { done: 40, total: 100 }));
    expect(row("large-v3-turbo")).not.toHaveTextContent(words.on_disk.split("{{")[0]);
  });
});

describe("the line in the foot of the new record", () => {
  const notice = () => screen.queryByTestId("not-ready");
  const missing = () => {
    world.components = [absent("ffmpeg")];
    world.deps = { ...allFound, ffmpegFound: false };
  };
  /** Missing and not something a press of "Get text" can bring (card 219). */
  const stuck = () => {
    missing();
    world.components = [{ ...absent("ffmpeg"), compatible: false }];
  };

  it("leads to the section of components and says nothing technical", async () => {
    stuck();
    await openSection();
    await click(screen.getByTestId("components-back"));
    expect(notice()).toBeInTheDocument();
    expect(notice()).toHaveTextContent(enShell.add.not_ready.ffmpeg);
    expect(notice()!.textContent).not.toMatch(/ffmpeg|yt-dlp/i);
  });

  it("says that a download goes on, and that it did not work", async () => {
    missing();
    world.hang = ["components_update"];
    await openSection();
    await click(button("ffmpeg", "download"));
    await click(screen.getByTestId("components-back"));
    const simple = enReadiness.simple as unknown as Words;
    expect(notice()).toHaveTextContent(say(simple.downloading, { names: names.ffmpeg }));
    await act(async () => world.pending["components_update:ffmpeg"].reject({ code: "network", message: "" }));
    await settle();
    // Card 219: said by the button, which tries again when pressed.
    expect(screen.getByTestId("fetch-failed")).toHaveTextContent(simple.download_failed);
  });
});

describe("the choice of a model", () => {
  const radios = () => within(section()).getAllByRole("radio") as HTMLInputElement[];

  it("marks the chosen one, recommends the bundled q8_0 turbo and saves another choice", async () => {
    world.models.push(model("large-v3-turbo-q8_0", ready));
    await openSection();
    expect(row("large-v3-turbo-q8_0")).toHaveTextContent(words.model.recommended);
    expect(row("large-v3-turbo")).not.toHaveTextContent(words.model.recommended);
    expect(radios().find((r) => r.checked)?.value).toBe("large-v3-turbo");
    await click(radios().find((r) => r.value === "small")!);
    expect(world.settings.whisperModel).toBe("small");
  });

  it("keeps an explicit choice and offers a smaller one when memory is short", async () => {
    vi.stubGlobal("navigator", Object.assign(window.navigator, { deviceMemory: 2 }));
    await openSection();
    expect(called("models_memory_advice")[0]).toEqual({ id: "large-v3-turbo", availableMb: 2048 });
    expect(world.settings.whisperModel).toBe("large-v3-turbo");
    await click(within(section()).getByRole("button", { name: new RegExp(`^${words.action.choose}`) }));
    expect(world.settings.whisperModel).toBe("small");
    delete (window.navigator as { deviceMemory?: number }).deviceMemory;
    vi.unstubAllGlobals();
  });

  it("warns a Ukrainian reader to set the language of the video", async () => {
    world.hint = "settings.models.warn.uk_set_language";
    await openSection();
    expect(within(section()).getByTestId("components-language-warning")).toHaveTextContent(
      (en as unknown as { models: { warn: Words } }).models.warn.uk_set_language,
    );
    expect(called("models_language_hint").length).toBeGreaterThan(0);
  });

  it("offers another model when the English one of the old version is absent", async () => {
    world.settings.whisperModel = "small.en-tdrz";
    world.models = [
      model("large-v3-turbo", ready),
      model("small.en-tdrz", { downloadable: false, legacy2x: true, sizeBytes: 0 }),
    ];
    await openSection();
    expect(row("small.en-tdrz")).toHaveTextContent(words.model.cannot_download);
    noButton("small.en-tdrz", "download");
    expect(world.settings.whisperModel).toBe("small.en-tdrz");
    await click(within(section()).getByRole("button", { name: words.model.use_recommended }));
    expect(world.settings.whisperModel).toBe("large-v3-turbo-q8_0");
  });
});

describe("keyboard and words", () => {
  it("is reached from the failure, with the focus inside the screen", async () => {
    world.deps = { ...allFound, ffmpegFound: false };
    world.components = [{ ...absent("ffmpeg"), compatible: false }];
    await start();
    await click(within(screen.getAllByTestId("not-ready")[0]).getByRole("button"));
    expect(screen.getByTestId("components-screen").contains(document.activeElement)).toBe(true);
  });

  it("has only real buttons and radios, each with a name", async () => {
    world.components = [component("yt-dlp", { updateAvailable: true }), absent("ffmpeg")];
    await openSection();
    const controls = [
      ...within(section()).getAllByRole("button"),
      ...within(section()).getAllByRole("radio"),
    ];
    for (const control of controls) {
      expect(control).toHaveAccessibleName();
      expect(control.tabIndex).toBeGreaterThanOrEqual(0);
    }
    const names = within(section())
      .getAllByRole("button")
      .map((b) => b.getAttribute("aria-label") ?? b.textContent);
    expect(new Set(names).size).toBe(names.length);
  });

  it("has the same keys in en, ru and uk", () => {
    const keys = (v: unknown, at = ""): string[] =>
      v && typeof v === "object"
        ? Object.entries(v).flatMap(([k, x]) => keys(x, `${at}.${k}`))
        : [at];
    for (const other of [ru, uk]) {
      expect(keys((other as unknown as { components: object }).components).sort()).toEqual(
        keys(words).sort(),
      );
    }
  });
});

// Card 215: the components are a screen of their own, opened from the left column.
describe("the screen of components", () => {
  it("opens from the left column on its own, not inside the settings", async () => {
    world.components = [absent("ffmpeg")];
    await openSection();
    expect(screen.getByTestId("components-screen")).toBeInTheDocument();
    expect(screen.queryByTestId("settings-screen")).not.toBeInTheDocument();
    expect(screen.queryByTestId("settings-advanced-toggle")).not.toBeInTheDocument();
    expect(screen.getByTestId("open-components")).toHaveAttribute("aria-current", "page");
    expect(screen.getByTestId("open-preferences-header")).not.toHaveAttribute("aria-current");
    expect(within(screen.getByTestId("components-screen")).getByRole("heading", { level: 2 })).toHaveTextContent(
      enShell.frame.components,
    );
  });

  it("goes back to the records with the focus on the button that opened it", async () => {
    await openSection();
    await click(screen.getByTestId("components-back"));
    expect(screen.queryByTestId("components-screen")).not.toBeInTheDocument();
    expect(screen.getByTestId("open-components")).toHaveFocus();
  });

  it("goes back with Escape", async () => {
    await openSection();
    fireEvent.keyDown(screen.getByTestId("components-screen"), { key: "Escape" });
    await settle();
    expect(screen.queryByTestId("components-screen")).not.toBeInTheDocument();
  });

  it("keeps the mark on the item while something is missing, on the screen too", async () => {
    world.components = [absent("ffmpeg")];
    world.deps = { ...world.deps, ffmpegFound: false };
    await openSection();
    expect(within(screen.getByTestId("open-components")).getByTestId("components-mark")).toBeInTheDocument();
  });

  it("names every row by plain words, the program name only as a note", async () => {
    world.components = [component("ffmpeg"), component("yt-dlp")];
    await openSection();
    const title = row("ffmpeg").querySelector(".component-name > span")!;
    expect(title.textContent).toBe(names.ffmpeg);
    expect(title.textContent).not.toMatch(/ffmpeg|yt-dlp|\bmodel/i);
    expect(row("ffmpeg").querySelector(".component-name > small")!.textContent).toMatch(/ffmpeg/);
  });

  it("a link to a field of the settings still opens the settings on that field", async () => {
    world.components = [component("ffmpeg", { source: "manual" })];
    await openSection();
    await click(within(row("ffmpeg")).getByRole("button", { name: new RegExp(`^${words.action.change_path}`) }));
    expect(screen.getByTestId("settings-screen")).toBeInTheDocument();
    expect(screen.queryByTestId("components-screen")).not.toBeInTheDocument();
  });
});
