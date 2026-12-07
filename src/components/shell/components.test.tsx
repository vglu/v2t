/**
 * Card 115: the section of components on the settings screen. The real <App/> is rendered and only
 * the Tauri transport is replaced.
 */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import App from "../../App";
import en from "../../locales/en/settings.json";
import ru from "../../locales/ru/settings.json";
import uk from "../../locales/uk/settings.json";
import type { ComponentStatus } from "../../types/components";
import type { ModelStatus } from "../../types/models";
import { defaultAppSettings, type AppSettings, type DependencyReport } from "../../types/settings";

type Words = Record<string, string>;
const words = (en as unknown as { components: Record<string, Words> & Words }).components;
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
      if (world.hang.includes(cmd)) return new Promise(() => {});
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
          return structuredClone(world.models);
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
          return done;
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
  await click(screen.getByTestId("open-preferences-header"));
  await click(screen.getByTestId("settings-advanced-toggle"));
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

  it("shows version, size, space taken and the technical name as a note", async () => {
    await openSection();
    const ffmpeg = row("ffmpeg");
    expect(ffmpeg).toHaveTextContent(words.name.ffmpeg);
    expect(ffmpeg).toHaveTextContent("ffprobe");
    expect(ffmpeg).toHaveTextContent("1.0");
    expect(ffmpeg).toHaveTextContent("10 ");
    expect(ffmpeg).toHaveTextContent("20 ");
  });

  it("offers going back where there is a version before, and calls it", async () => {
    world.components = [component("ffmpeg", { previous: "0.9" })];
    await openSection();
    await click(button("ffmpeg", "rollback"));
    expect(called("components_rollback")).toEqual([{ name: "ffmpeg" }]);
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
    await click(screen.getByTestId("open-preferences-header"));
    await click(screen.getByTestId("settings-advanced-toggle"));

    expect(within(section()).getByText(words.task_running)).toBeVisible();
    expect(button("ffmpeg", "update")).toBeDisabled();
    expect(button("ffmpeg", "rollback")).toBeDisabled();
    expect(button("ffmpeg", "update")).toHaveAccessibleDescription(words.task_running);
    expect(within(section()).getByRole("button", { name: words.action.update_all })).toBeDisabled();
  });
});

describe("a failure says what to do next, and that the old version still works", () => {
  const view = (code: string, more: object = {}) => ({ code, message: "raw words", ...more });

  it.each([
    ["checksum", view("checksum"), words.error.checksum],
    ["network", view("network"), words.error.network],
    ["no_space", view("no_space", { neededMb: 540, freeMb: 12 }), say(words.error.no_space, { needed: 540, free: 12 })],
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
      models_install: { key: "settings.models.error.no_space", message: "x", neededMb: 90, freeMb: 3 },
    };
    await openSection();
    await click(button("large-v3-turbo", "download"));
    expect(within(row("large-v3-turbo")).getByRole("alert")).toHaveTextContent(
      say(words.error.no_space, { needed: 90, free: 3 }),
    );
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

  it("Lite: from opening the program to a run in three actions at most", async () => {
    lite();
    await start();
    let actions = 0;
    const act1 = async (element: HTMLElement) => {
      actions += 1;
      await click(element);
    };
    // The reason on the add screen leads to the section.
    await act1(within(screen.getAllByTestId("not-ready")[0]).getByRole("button"));
    await act1(within(section()).getByRole("button", { name: say(words.download_needed, { size: 1230 }) }));
    await settle();
    expect(called("components_update").map((a) => a.name)).toEqual(["yt-dlp", "deno", "ffmpeg"]);
    expect(called("models_install").map((a) => a.id)).toEqual(["large-v3-turbo"]);
    // The run began by itself: the text is on its way.
    expect(called("acquire_media_item")).toHaveLength(1);
    expect(screen.queryByTestId("settings-screen")).not.toBeInTheDocument();
    expect(actions).toBeLessThanOrEqual(3);
  });

  it("does not download anything without a press", async () => {
    lite();
    await openSection();
    expect(called("components_update")).toEqual([]);
    expect(called("models_install")).toEqual([]);
  });
});

describe("the choice of a model", () => {
  const radios = () => within(section()).getAllByRole("radio") as HTMLInputElement[];

  it("marks the chosen one, recommends turbo and saves another choice", async () => {
    await openSection();
    expect(row("large-v3-turbo")).toHaveTextContent(words.model.recommended);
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
    expect(world.settings.whisperModel).toBe("large-v3-turbo");
  });
});

describe("keyboard and words", () => {
  it("is reached from the failure, with the focus inside the section", async () => {
    world.deps = { ...allFound, ffmpegFound: false };
    world.components = [absent("ffmpeg")];
    await start();
    await click(within(screen.getAllByTestId("not-ready")[0]).getByRole("button"));
    expect(section().contains(document.activeElement)).toBe(true);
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
