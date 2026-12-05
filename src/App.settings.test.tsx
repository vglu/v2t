/**
 * Card 53: settings must not be lost.
 *
 * The real <App/> is rendered and only the Tauri transport is replaced
 * (`mockIPC`), so every call goes through the same chain as in the app.
 */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import App from "./App";
import { storedState } from "./lib/queueLifecycle/testPorts";
import { applyPreset } from "./lib/profiles";
import { defaultAppSettings, type AppSettings } from "./types/settings";

const LOAD_ERROR =
  "Invalid settings JSON: EOF\nSettings file: C:\\cfg\\settings.json\nCopy of the previous version: C:\\cfg\\settings.json.bak";

type Handler = (args: Record<string, unknown>) => unknown;

let saved: AppSettings[] = [];
let calls: string[] = [];

const lastSaved = (): AppSettings | undefined => saved[saved.length - 1];

function mockBackend(handlers: Record<string, Handler>) {
  mockWindows("main");
  mockIPC((cmd, args) => {
    calls.push(cmd);
    if (cmd === "save_settings") {
      saved.push((args as { settings: AppSettings }).settings);
      // A test may delay or fail the write.
      return handlers.save_settings?.((args ?? {}) as Record<string, unknown>) ?? null;
    }
    const handler = handlers[cmd];
    if (handler) return handler((args ?? {}) as Record<string, unknown>);
    if (cmd === "load_ui_queue_state") return { items: [], disk: {} };
    if (cmd === "list_whisper_models") return [];
    if (cmd === "default_documents_dir") return "C:\\Docs";
    return null;
  });
}

function settingsWith(patch: Partial<AppSettings>): AppSettings {
  return { ...defaultAppSettings, outputDir: "C:\\Out", ...patch };
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((r) => {
    resolve = r;
  });
  return { promise, resolve };
}

/** Let pending invoke promises and the state updates behind them finish. */
async function settle() {
  await act(async () => {
    await new Promise((r) => setTimeout(r, 30));
  });
}

async function click(element: HTMLElement) {
  fireEvent.click(element);
  await settle();
}

const button = (name: string | RegExp) => screen.getByRole("button", { name });
const wizard = () => screen.getByTestId("onboarding-wizard");
const wizardButton = (name: string | RegExp) =>
  within(wizard()).getByRole("button", { name });
/** The guide no longer opens by itself (card 101): the header button opens it. */
async function openGuide() {
  await settle();
  await click(screen.getByTestId("open-setup-guide"));
}

async function switchLanguage(value: string) {
  fireEvent.change(screen.getByTestId("header-language-switcher"), {
    target: { value },
  });
  await settle();
}

beforeEach(() => {
  saved = [];
  calls = [];
  localStorage.clear();
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  vi.restoreAllMocks();
});

describe("settings that were not read are never written", () => {
  const failingLoad = {
    load_settings: () => {
      throw LOAD_ERROR;
    },
  };

  it("shows the error with the file, the copy and a Retry button", async () => {
    mockBackend(failingLoad);
    render(<App />);

    const alert = await screen.findByTestId("settings-load-error");
    expect(alert).toHaveAttribute("role", "alert");
    expect(alert).toHaveTextContent("Nothing will be saved");
    expect(alert).toHaveTextContent("C:\\cfg\\settings.json.bak");
    expect(within(alert).getByRole("button", { name: "Retry" })).toBeEnabled();
  });

  describe("queue readiness without yt-dlp", () => {
    it("starts a local file but leaves a URL waiting", async () => {
      const item = (id: string, kind: "file" | "url", source: string) => ({
        id, kind, source, displayLabel: id, language: null,
        acquire: { status: "pending", attempts: 0 },
        transcribe: { status: "pending", attempts: 0 },
      });
      const acquired: string[] = [];
      const indexes: number[] = [];
      mockBackend({
        load_settings: () => settingsWith({ onboardingCompleted: true, transcriptionMode: "browserWhisper" }),
        check_dependencies: () => ({ ffmpegFound: true, ytDlpFound: false, whisperCliFound: false, whisperModelReady: false }),
        load_ui_queue_state: () => storedState([item("remote", "url", "https://example.com/a"), item("local", "file", "C:\\media\\a.mp4")]),
        acquire_media_item: (args) => {
          acquired.push(args.source as string);
          indexes.push(args.jobIndex as number);
          return { kind: "completed", transcriptPath: "C:\\Out\\a.txt", summary: "saved" };
        },
      });
      render(<App />);
      await screen.findByText("local");
      await waitFor(() => expect(screen.getByTestId("start-queue")).toBeEnabled());
      await click(screen.getByTestId("start-queue"));
      await waitFor(() => expect(screen.getByTestId("job-status-local")).toHaveTextContent("done"));
      expect(acquired).toEqual(["C:\\media\\a.mp4"]);
      expect(indexes).toEqual([2]);
      expect(screen.getByTestId("job-status-remote")).toHaveTextContent("pending");
      // Only the link is left: the reason and a button, not a pale button (card 96).
      expect(screen.queryByTestId("start-queue")).toBeNull();
      expect(screen.getByTestId("not-ready")).toBeInTheDocument();
    });

    it("transcribes an already acquired URL without yt-dlp", async () => {
      mockBackend({
        load_settings: () => settingsWith({ onboardingCompleted: true, transcriptionMode: "browserWhisper" }),
        check_dependencies: () => ({ ffmpegFound: true, ytDlpFound: false, whisperCliFound: false, whisperModelReady: false }),
        load_ui_queue_state: () => storedState([{
          id: "acquired", kind: "url", source: "https://example.com/a", displayLabel: "acquired",
          language: null, acquire: { status: "done", attempts: 1 }, transcribe: { status: "pending", attempts: 0 },
          artifact: { workDir: "C:\\Temp\\a", wavPaths: ["C:\\Temp\\a\\a.wav"], sourceMediaFiles: [],
            sourceMediaFilesAreAudio: false, date: "2026-01-01", displayLabel: "acquired", nTracks: 1, bytesOnDisk: 1 },
        }]),
        transcribe_artifact: () => ({ transcriptPath: "C:\\Out\\a.txt", summary: "saved" }),
      });
      render(<App />);
      await screen.findByText("acquired");
      await waitFor(() => expect(screen.getByTestId("start-queue")).toBeEnabled());
      await click(screen.getByTestId("start-queue"));
      await waitFor(() => expect(screen.getByTestId("job-status-acquired")).toHaveTextContent("done"));
      expect(calls).toContain("transcribe_artifact");
      expect(calls).not.toContain("acquire_media_item");
    });
  });

  it("does not save from the language switcher", async () => {
    mockBackend(failingLoad);
    render(<App />);
    await settle();

    await switchLanguage("en");

    expect(saved).toEqual([]);
  });

  it("does not save from Preferences (Save and Use Documents)", async () => {
    mockBackend(failingLoad);
    render(<App />);
    await settle();

    await click(screen.getByTestId("open-preferences-header"));
    fireEvent.change(screen.getByLabelText("Filename template"), {
      target: { value: "{title}-x" },
    });
    await click(button("Save changes"));
    expect(screen.getByTestId("preferences-sheet")).toBeInTheDocument();
    await click(button("Use Documents"));

    expect(saved).toEqual([]);
  });

  it("does not save from the queue output chips", async () => {
    mockBackend(failingLoad);
    render(<App />);
    await settle();

    await click(button(/^Subtitles/));

    expect(saved).toEqual([]);
  });

  it("does not save from the setup guide, including Skip", async () => {
    mockBackend(failingLoad);
    render(<App />);
    await settle();

    await click(screen.getByTestId("open-setup-guide"));
    await click(wizardButton("Next")); // welcome
    await click(wizardButton("Next")); // profile
    await click(wizardButton("Finish later"));

    expect(saved).toEqual([]);
    expect(calls).not.toContain("api_server_apply");
  });

  it("does not save while settings are still loading", async () => {
    const load = deferred<AppSettings>();
    mockBackend({ load_settings: () => load.promise });
    render(<App />);
    await settle();

    await switchLanguage("de");
    await click(button(/^Subtitles/));

    expect(saved).toEqual([]);
  });

  it("Retry loads the settings, and saving works with them", async () => {
    let attempts = 0;
    mockBackend({
      load_settings: () => {
        attempts += 1;
        if (attempts === 1) throw LOAD_ERROR;
        return settingsWith({ apiKey: "sk-real", filenameTemplate: "mine" });
      },
    });
    render(<App />);

    const alert = await screen.findByTestId("settings-load-error");
    await click(within(alert).getByRole("button", { name: "Retry" }));

    await waitFor(() =>
      expect(screen.queryByTestId("settings-load-error")).not.toBeInTheDocument(),
    );
    expect(saved).toEqual([]);
    // The REST server could not start at launch without settings.
    expect(calls).toContain("api_server_apply");

    await switchLanguage("en");
    expect(saved).toHaveLength(1);
    expect(saved[0]).toMatchObject({
      apiKey: "sk-real",
      filenameTemplate: "mine",
      uiLanguage: "en",
    });
  });

  it("opens without an error outside the Tauri runtime", async () => {
    // `clearMocks` leaves an empty object behind; a plain browser has none.
    Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
    render(<App />);
    await settle();

    expect(screen.queryByTestId("settings-load-error")).not.toBeInTheDocument();
    expect(screen.getByTestId("open-preferences-header")).toBeInTheDocument();
  });
});

describe("keys the credential store could not read", () => {
  it("tells the user and sends the mark back on save", async () => {
    mockBackend({
      load_settings: () => settingsWith({ unreadSecrets: ["apiKey", "hfToken"] }),
    });
    render(<App />);

    const notice = await screen.findByTestId("unread-secrets-notice");
    expect(notice).toHaveTextContent("API key");
    expect(notice).toHaveTextContent("Hugging Face token");
    expect(notice).not.toHaveTextContent("Gemini");

    await click(screen.getByTestId("open-preferences-header"));
    expect(
      within(screen.getByTestId("preferences-sheet")).getByTestId("unread-secrets-notice"),
    ).toBeInTheDocument();
    await click(screen.getByTestId("preferences-close"));

    await switchLanguage("en");
    expect(lastSaved()?.unreadSecrets).toEqual(["apiKey", "hfToken"]);
  });

  it("shows no notice when every key was read", async () => {
    mockBackend({ load_settings: () => settingsWith({}) });
    render(<App />);
    await settle();

    expect(screen.queryByTestId("unread-secrets-notice")).not.toBeInTheDocument();
  });
});

describe("the setup guide applies only its own fields to fresh settings", () => {
  beforeEach(() => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue(
      "Mozilla/5.0 (Windows NT 10.0; Win64; x64)",
    );
  });

  const fresh = () => settingsWith({ onboardingCompleted: false });

  /** welcome → profile (Power) → output → tools */
  async function openToolsStep() {
    await openGuide();
    // The guide resets to its first step in an effect after it appears.
    await settle();
    await click(wizardButton("Next"));
    await click(screen.getByTestId("onboarding-profile-power"));
    await click(wizardButton("Next"));
    await click(wizardButton("Next"));
  }

  it("sets the yt-dlp node runtime from the nodejs shortcut", async () => {
    mockBackend({ load_settings: fresh });
    render(<App />);
    await openToolsStep();

    await click(wizardButton("nodejs"));
    expect(within(wizard()).getByRole("textbox", {
      name: "yt-dlp JavaScript runtimes for EJS",
    })).toHaveValue("node");
  });

  /** While a download runs, the user closes the guide and types an API key. */
  async function typeKeyInPreferences(save: boolean) {
    await click(within(wizard()).getByRole("button", { name: /close/i }));
    await click(screen.getByTestId("open-preferences-header"));
    await click(
      document.querySelector<HTMLInputElement>(
        'input[name="transcription-mode"][value="httpApi"]',
      )!,
    );
    await click(screen.getByTestId("prefs-depth-engine"));
    fireEvent.change(
      document.querySelector<HTMLInputElement>('input[type="password"]')!,
      { target: { value: "sk-typed-meanwhile" } },
    );
    if (save) {
      await click(button("Save changes"));
      await click(screen.getByTestId("preferences-close"));
    }
  }

  const downloads = [
    {
      name: "media tools",
      command: "download_media_tools",
      result: { ffmpegPath: "C:\\t\\ffmpeg.exe", ytDlpPath: "C:\\t\\yt-dlp.exe" },
      expected: { ffmpegPath: "C:\\t\\ffmpeg.exe", ytDlpPath: "C:\\t\\yt-dlp.exe" },
      start: async () => {
        await openToolsStep();
        await click(wizardButton("Install ffmpeg & yt-dlp for me"));
      },
    },
    {
      name: "Deno",
      command: "install_deno",
      result: { jsRuntimes: "deno:C:\\t\\deno.exe" },
      expected: { ytDlpJsRuntimes: "deno:C:\\t\\deno.exe" },
      start: async () => {
        await openToolsStep();
        await click(wizardButton(/install Deno/i));
      },
    },
    {
      name: "whisper-cli",
      command: "download_whisper_cli",
      result: { whisperCliPath: "C:\\t\\whisper-cli.exe" },
      expected: { whisperCliPath: "C:\\t\\whisper-cli.exe" },
      start: async () => {
        await openToolsStep();
        await click(wizardButton("Next")); // tools
        await click(wizardButton("Next")); // mode (local)
        await click(wizardButton(/Download whisper-cli/));
      },
    },
  ];

  for (const download of downloads) {
    it(`keeps a key saved during the ${download.name} download`, async () => {
      const pending = deferred<unknown>();
      mockBackend({ load_settings: fresh, [download.command]: () => pending.promise });
      render(<App />);
      await download.start();
      expect(calls).toContain(download.command);

      await typeKeyInPreferences(true);
      expect(lastSaved()?.apiKey).toBe("sk-typed-meanwhile");
      const savesBefore = saved.length;

      pending.resolve(download.result);
      await settle();

      expect(saved.length).toBeGreaterThan(savesBefore);
      expect(lastSaved()).toMatchObject({
        ...download.expected,
        apiKey: "sk-typed-meanwhile",
        transcriptionMode: "httpApi",
      });
    });

    it(`keeps the unsaved Preferences draft during the ${download.name} download`, async () => {
      const pending = deferred<unknown>();
      mockBackend({ load_settings: fresh, [download.command]: () => pending.promise });
      render(<App />);
      await download.start();

      await typeKeyInPreferences(false);
      pending.resolve(download.result);
      await settle();
      // The download itself must not commit the user's unsaved edit.
      expect(lastSaved()?.apiKey).toBe("");

      await click(button("Save changes"));

      expect(lastSaved()).toMatchObject({
        ...download.expected,
        apiKey: "sk-typed-meanwhile",
      });
    });
  }
});

function mockWindowsUserAgent() {
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue(
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64)",
  );
}

async function showDepth(depth: "essentials" | "engine" | "advanced") {
  await click(screen.getByTestId(`prefs-depth-${depth}`));
}

const transcriptionMode = (value: string) =>
  document.querySelector<HTMLInputElement>(
    `input[name="transcription-mode"][value="${value}"]`,
  )!;

const apiKeyInput = () =>
  document.querySelector<HTMLInputElement>(
    '#prefs-focus-api-credentials input[type="password"]',
  )!;

/** In the open Preferences sheet: switch to the online mode and type a key. */
async function typeApiKey(value: string) {
  await showDepth("essentials");
  await click(transcriptionMode("httpApi"));
  await showDepth("engine");
  fireEvent.change(apiKeyInput(), { target: { value } });
  await settle();
}

type SettingsOperation = {
  name: string;
  /** Backend command the operation waits for. */
  command: string;
  result: unknown;
  expected: Partial<AppSettings>;
  /** Click the button in the open Preferences sheet. */
  start: () => Promise<void>;
};

const mediaTools: SettingsOperation = {
  name: "media tools download",
  command: "download_media_tools",
  result: { ffmpegPath: "C:\\t\\ffmpeg.exe", ytDlpPath: "C:\\t\\yt-dlp.exe" },
  expected: { ffmpegPath: "C:\\t\\ffmpeg.exe", ytDlpPath: "C:\\t\\yt-dlp.exe" },
  start: async () => {
    await showDepth("advanced");
    await click(button("Download ffmpeg & yt-dlp for me"));
  },
};

/** Buttons that save as soon as a long backend call returns. */
const savingOperations: SettingsOperation[] = [
  {
    name: "Use Documents",
    command: "default_documents_dir",
    result: "D:\\MyDocs",
    expected: { outputDir: "D:\\MyDocs" },
    start: async () => {
      await showDepth("essentials");
      await click(button("Use Documents"));
    },
  },
  {
    name: "whisper-cli download",
    command: "download_whisper_cli",
    result: { whisperCliPath: "C:\\t\\whisper-cli.exe" },
    expected: { whisperCliPath: "C:\\t\\whisper-cli.exe" },
    start: async () => {
      await showDepth("essentials");
      await click(transcriptionMode("localWhisper"));
      await showDepth("engine");
      await click(button("Download whisper-cli for me (Windows)"));
    },
  },
  mediaTools,
  {
    name: "Deno install",
    command: "install_deno",
    result: { jsRuntimes: "deno:C:\\t\\deno.exe" },
    expected: { ytDlpJsRuntimes: "deno:C:\\t\\deno.exe" },
    start: async () => {
      await showDepth("advanced");
      await click(screen.getByText("Download & install Deno for me"));
    },
  },
];

/** Pickers only edit the draft, but they also outlive the render that opened them. */
const pickerOperations: SettingsOperation[] = [
  {
    name: "output folder dialog",
    command: "plugin:dialog|open",
    result: "D:\\Picked",
    expected: { outputDir: "D:\\Picked" },
    start: async () => {
      await showDepth("essentials");
      await click(button("Browse…"));
    },
  },
  {
    name: "models folder dialog",
    command: "plugin:dialog|open",
    result: "D:\\Models",
    expected: { whisperModelsDir: "D:\\Models" },
    start: async () => {
      await showDepth("essentials");
      await click(transcriptionMode("localWhisper"));
      await showDepth("engine");
      await click(button("Browse…"));
    },
  },
  {
    name: "whisper-cli file dialog",
    command: "plugin:dialog|open",
    result: "D:\\whisper-cli.exe",
    expected: { whisperCliPath: "D:\\whisper-cli.exe" },
    start: async () => {
      await showDepth("essentials");
      await click(transcriptionMode("localWhisper"));
      await showDepth("engine");
      await click(screen.getByText("Pick file…"));
    },
  },
];

/** The backend call of an operation, held until the test releases it. Only the
 * first call after `hold` is held: loading settings (at startup and on Retry)
 * asks for the documents dir too and must be answered at once. */
function holdable(operation: SettingsOperation) {
  const pending = deferred<unknown>();
  let armed = false;
  return {
    handler: () => {
      if (!armed) return "C:\\Docs";
      armed = false;
      return pending.promise;
    },
    hold: () => {
      armed = true;
    },
    release: async () => {
      pending.resolve(operation.result);
      await settle();
    },
  };
}

describe("Preferences operations apply only their own fields to fresh settings", () => {
  beforeEach(mockWindowsUserAgent);

  async function startOperation(operation: SettingsOperation) {
    const call = holdable(operation);
    mockBackend({
      load_settings: () => settingsWith({}),
      [operation.command]: call.handler,
    });
    render(<App />);
    await settle();
    await click(screen.getByTestId("open-preferences-header"));
    call.hold();
    await operation.start();
    expect(calls).toContain(operation.command);
    return call;
  }

  for (const operation of savingOperations) {
    it(`keeps a key saved during: ${operation.name}`, async () => {
      const call = await startOperation(operation);
      await typeApiKey("sk-typed-meanwhile");
      await click(button("Save changes"));
      const savesBefore = saved.length;

      await call.release();

      expect(saved.length).toBeGreaterThan(savesBefore);
      expect(lastSaved()).toMatchObject({
        ...operation.expected,
        apiKey: "sk-typed-meanwhile",
        transcriptionMode: "httpApi",
      });
    });

    it(`keeps the draft, without committing it, during: ${operation.name}`, async () => {
      const call = await startOperation(operation);
      await typeApiKey("sk-typed-meanwhile");

      await call.release();
      expect(lastSaved()).toMatchObject({ ...operation.expected, apiKey: "" });

      await click(button("Save changes"));
      expect(lastSaved()).toMatchObject({
        ...operation.expected,
        apiKey: "sk-typed-meanwhile",
      });
    });
  }

  for (const operation of pickerOperations) {
    it(`keeps the draft edited during: ${operation.name}`, async () => {
      const call = await startOperation(operation);
      await typeApiKey("sk-typed-meanwhile");

      await call.release();
      await click(button("Save changes"));

      expect(lastSaved()).toMatchObject({
        ...operation.expected,
        apiKey: "sk-typed-meanwhile",
      });
    });
  }
});

describe("REST token synchronization", () => {
  function backend(enabled: boolean, token: string, fail: "apply" | "regenerate" | null = null) {
    let stored = settingsWith({
      profileId: "custom",
      apiServer: { enabled, port: 8788, bearerToken: token },
    });
    const info = () => ({
      enabled: stored.apiServer.enabled,
      running: stored.apiServer.enabled,
      port: stored.apiServer.port,
      bearerToken: stored.apiServer.bearerToken,
      baseUrl: "http://127.0.0.1:8788",
    });
    mockBackend({
      load_settings: () => stored,
      save_settings: (args) => {
        stored = args.settings as AppSettings;
        return null;
      },
      get_api_server_info: info,
      api_server_regenerate_token: () => {
        stored = { ...stored, apiServer: { ...stored.apiServer, bearerToken: "new-token" } };
        if (fail === "regenerate") throw new Error("bind failed");
        return info();
      },
      api_server_apply: () => {
        if (stored.apiServer.enabled && !stored.apiServer.bearerToken) {
          stored = { ...stored, apiServer: { ...stored.apiServer, bearerToken: "new-token" } };
        }
        if (fail === "apply") throw new Error("bind failed");
        return info();
      },
    });
  }

  async function openAdvanced() {
    await click(screen.getByTestId("open-preferences-header"));
    await showDepth("advanced");
  }

  it.each(["Apply", "Regenerate"])("keeps the rotated token when Save overlaps a pending %s", async (pending) => {
    let stored = settingsWith({
      profileId: "custom",
      apiServer: { enabled: false, port: 8788, bearerToken: "" },
    });
    const firstApply = deferred<void>();
    const regenerate = deferred<void>();
    const info = () => ({
      ...stored.apiServer,
      running: stored.apiServer.enabled,
      baseUrl: "http://127.0.0.1:8788",
    });
    mockBackend({
      load_settings: () => stored,
      save_settings: (args) => { stored = args.settings as AppSettings; },
      get_api_server_info: info,
      api_server_apply: () => {
        if (!stored.apiServer.enabled || stored.apiServer.bearerToken) return info();
        stored = { ...stored, apiServer: { ...stored.apiServer, bearerToken: "first-token" } };
        const reply = info();
        return firstApply.promise.then(() => reply);
      },
      api_server_regenerate_token: () => {
        stored = { ...stored, apiServer: { ...stored.apiServer, bearerToken: "rotated-token" } };
        const reply = info();
        return regenerate.promise.then(() => reply);
      },
    });
    render(<App />);
    await settle();
    await openAdvanced();
    await click(screen.getByTestId("api-server-toggle"));
    await click(button("Save changes"));
    expect(stored.apiServer.bearerToken).toBe("first-token");

    if (pending === "Regenerate") await act(async () => firstApply.resolve());
    await click(button("Regenerate token"));
    if (pending === "Apply") {
      await act(async () => firstApply.resolve());
    } else {
      expect(stored.apiServer.bearerToken).toBe("rotated-token");
      fireEvent.change(screen.getByTestId("api-server-port"), { target: { value: "9999" } });
      await click(button("Save changes"));
    }
    await act(async () => regenerate.resolve());
    expect(await screen.findByText("New token generated")).toBeInTheDocument();

    if (pending === "Apply") {
      fireEvent.change(screen.getByTestId("api-server-port"), { target: { value: "9999" } });
      await click(button("Save changes"));
    }
    await waitFor(() => expect(lastSaved()?.apiServer.port).toBe(9999));
    expect(lastSaved()?.apiServer).toEqual({ enabled: true, port: 9999, bearerToken: "rotated-token" });
  });

  it("keeps the regenerated token and unsaved draft fields on the next save", async () => {
    backend(true, "old-token");
    render(<App />);
    await settle();
    await openAdvanced();
    fireEvent.change(screen.getByTestId("api-server-port"), { target: { value: "9999" } });
    await click(button("Regenerate token"));
    await click(button("Save changes"));
    expect(lastSaved()?.apiServer).toEqual({ enabled: true, port: 9999, bearerToken: "new-token" });
  });

  it("rolls back a failed Save overlapping Regenerate without reverting the token", async () => {
    let stored = settingsWith({
      profileId: "custom",
      apiServer: { enabled: true, port: 8788, bearerToken: "old-token" },
    });
    const regenerate = deferred<void>();
    const info = () => ({
      ...stored.apiServer,
      running: true,
      baseUrl: "http://127.0.0.1:8788",
    });
    mockBackend({
      load_settings: () => stored,
      get_api_server_info: info,
      api_server_regenerate_token: async () => {
        stored = { ...stored, apiServer: { ...stored.apiServer, bearerToken: "new-token" } };
        await regenerate.promise;
        return info();
      },
      save_settings: (args) => {
        if (saved.length === 1) throw new Error("disk full");
        stored = args.settings as AppSettings;
        return null;
      },
      api_server_apply: info,
    });
    render(<App />);
    await settle();
    await openAdvanced();
    const port = screen.getByTestId("api-server-port");
    fireEvent.change(port, { target: { value: "9999" } });
    await click(button("Regenerate token"));
    expect(calls).toContain("api_server_regenerate_token");
    await click(button("Save changes"));
    expect(saved).toHaveLength(0);

    await act(async () => regenerate.resolve());
    expect(await screen.findByText("Could not save settings.")).toBeInTheDocument();
    expect(lastSaved()?.apiServer).toEqual({ enabled: true, port: 9999, bearerToken: "new-token" });
    expect(port).toHaveValue("9999");
    expect(button("Save changes")).toBeEnabled();
    expect(button("Discard changes")).toBeEnabled();
    await click(screen.getByTestId("preferences-close"));
    await click(button(/discard & close|discard and close/i));
    expect(screen.queryByTestId("preferences-sheet")).not.toBeInTheDocument();

    await switchLanguage("de");
    expect(lastSaved()).toMatchObject({
      uiLanguage: "de",
      apiServer: { enabled: true, port: 8788, bearerToken: "new-token" },
    });
  });

  it("keeps the regenerated token in committed settings when the draft is discarded", async () => {
    backend(true, "old-token");
    render(<App />);
    await settle();
    await openAdvanced();
    fireEvent.change(screen.getByTestId("api-server-port"), { target: { value: "9999" } });
    await click(button("Regenerate token"));
    await click(button("Discard changes"));
    await switchLanguage("de");
    expect(lastSaved()?.apiServer).toEqual({ enabled: true, port: 8788, bearerToken: "new-token" });
  });

  it("Apply / restart server saves only the server settings", async () => {
    backend(false, "");
    render(<App />);
    await settle();
    await click(screen.getByTestId("open-preferences-header"));
    await typeApiKey("sk-draft-only");
    await showDepth("advanced");
    await click(screen.getByTestId("api-server-toggle"));

    await click(button("Apply / restart server"));
    expect(saved).toHaveLength(1);
    expect(lastSaved()).toMatchObject({ apiKey: "", apiServer: { enabled: true } });
    expect(calls).toContain("api_server_apply");

    // The other edit is still a draft, and Save writes it.
    expect(button("Save changes")).toBeEnabled();
    await click(button("Save changes"));
    expect(lastSaved()).toMatchObject({ apiKey: "sk-draft-only", apiServer: { enabled: true } });
  });

  for (const action of ["Save changes", "Apply / restart server"]) {
    it(`keeps the first token generated by ${action} on later saves`, async () => {
      backend(false, "");
      render(<App />);
      await settle();
      await openAdvanced();
      await click(screen.getByTestId("api-server-toggle"));
      await click(button(action));
      expect(screen.getByTestId("api-server-token")).toHaveValue("new-token");
      fireEvent.change(screen.getByTestId("api-server-port"), { target: { value: "9999" } });
      await click(button("Save changes"));
      expect(lastSaved()?.apiServer).toEqual({ enabled: true, port: 9999, bearerToken: "new-token" });
      await switchLanguage("de");
      expect(lastSaved()?.apiServer.bearerToken).toBe("new-token");
    });
  }

  it("keeps a regenerated token even when restarting the server fails", async () => {
    backend(true, "old-token", "regenerate");
    render(<App />);
    await settle();
    await openAdvanced();
    fireEvent.change(screen.getByTestId("api-server-port"), { target: { value: "9999" } });
    await click(button("Regenerate token"));
    expect(screen.getByText("bind failed")).toBeInTheDocument();
    await click(button("Save changes"));
    expect(lastSaved()?.apiServer.bearerToken).toBe("new-token");
  });

  it("keeps a first token even when starting the server fails", async () => {
    backend(false, "", "apply");
    render(<App />);
    await settle();
    await openAdvanced();
    await click(screen.getByTestId("api-server-toggle"));
    await click(button("Save changes"));
    await switchLanguage("de");
    expect(lastSaved()?.apiServer.bearerToken).toBe("new-token");
  });
});

describe("nothing built on unread settings is ever saved", () => {
  beforeEach(mockWindowsUserAgent);

  /** Load fails, Retry is still reading when the operation starts in Preferences,
   * and the operation ends after the real settings arrived. */
  async function startDuringRetry(operation: SettingsOperation) {
    const call = holdable(operation);
    const retry = deferred<AppSettings>();
    let attempts = 0;
    mockBackend({
      load_settings: () => {
        attempts += 1;
        if (attempts === 1) throw LOAD_ERROR;
        return retry.promise;
      },
      [operation.command]: call.handler,
    });
    render(<App />);
    const alert = await screen.findByTestId("settings-load-error");
    await click(within(alert).getByRole("button", { name: "Retry" }));
    await click(screen.getByTestId("open-preferences-header"));
    call.hold();
    await operation.start();
    expect(calls).toContain(operation.command);

    retry.resolve(settingsWith({ apiKey: "sk-real", filenameTemplate: "mine" }));
    await settle();
    expect(screen.queryByTestId("settings-load-error")).not.toBeInTheDocument();
    return call;
  }

  const real = { apiKey: "sk-real", filenameTemplate: "mine" };

  for (const operation of savingOperations) {
    it(`saves the real settings after Retry: ${operation.name}`, async () => {
      const call = await startDuringRetry(operation);

      await call.release();

      expect(saved).toHaveLength(1);
      expect(saved[0]).toMatchObject({ ...real, ...operation.expected });
    });
  }

  for (const operation of pickerOperations) {
    it(`keeps the real draft after Retry: ${operation.name}`, async () => {
      const call = await startDuringRetry(operation);

      await call.release();
      expect(saved).toEqual([]);
      await click(button("Save changes"));

      expect(saved).toHaveLength(1);
      expect(saved[0]).toMatchObject({ ...real, ...operation.expected });
    });
  }
});

describe("changes made while a Preferences save is in flight", () => {
  beforeEach(mockWindowsUserAgent);

  /** Preferences Save of a new key whose write has not finished yet. */
  async function savingKey(handlers: Record<string, Handler> = {}) {
    const write = deferred<null>();
    let writes = 0;
    mockBackend({
      load_settings: () => settingsWith({}),
      save_settings: () => (++writes === 1 ? write.promise : null),
      ...handlers,
    });
    render(<App />);
    await settle();
    await click(screen.getByTestId("open-preferences-header"));
    return {
      press: async () => {
        await typeApiKey("sk-in-flight");
        await click(button("Save changes"));
        expect(saved).toHaveLength(1);
      },
      finish: async () => {
        write.resolve(null);
        await settle();
      },
    };
  }

  async function closeDiscarding() {
    await click(screen.getByTestId("preferences-close"));
    await click(button(/discard & close|discard and close/i));
    expect(screen.queryByTestId("preferences-sheet")).not.toBeInTheDocument();
  }

  it("a download that ends meanwhile keeps the key being saved", async () => {
    const download = deferred<unknown>();
    const save = await savingKey({ download_media_tools: () => download.promise });
    await mediaTools.start();
    await save.press();

    download.resolve(mediaTools.result);
    await settle();
    await save.finish();

    expect(lastSaved()).toMatchObject({
      ...mediaTools.expected,
      apiKey: "sk-in-flight",
    });
  });

  it("the language switcher keeps the key being saved", async () => {
    const save = await savingKey();
    await save.press();
    await closeDiscarding();

    await switchLanguage("en");
    await save.finish();

    expect(lastSaved()).toMatchObject({ uiLanguage: "en", apiKey: "sk-in-flight" });
  });

  it("a queue output chip keeps the key being saved", async () => {
    const save = await savingKey();
    await save.press();
    await closeDiscarding();

    await click(button(/^Subtitles/));
    await save.finish();

    expect(lastSaved()).toMatchObject({
      exportWebVtt: !defaultAppSettings.exportWebVtt,
      apiKey: "sk-in-flight",
    });
  });

  it("a failed Preferences save leaves the edits unsaved and uncommitted", async () => {
    let writes = 0;
    mockBackend({
      load_settings: () => settingsWith({}),
      save_settings: () => {
        if (++writes === 1) throw "disk full";
        return null;
      },
    });
    render(<App />);
    await settle();
    await click(screen.getByTestId("open-preferences-header"));
    await typeApiKey("sk-rejected");
    await click(button("Save changes"));

    expect(button("Save changes")).toBeEnabled();
    await closeDiscarding();
    await switchLanguage("en");
    expect(lastSaved()?.apiKey).toBe("");
  });
});

describe("a deprecated Gemini model replaced at startup", () => {
  it("is not reverted by a Preferences draft opened before the check ended", async () => {
    const check = deferred<unknown>();
    mockBackend({
      load_settings: () =>
        settingsWith({
          visionMode: "gemini",
          geminiApiKey: "g-key",
          geminiModel: "gemini-old",
        }),
      validate_gemini_model: () => check.promise,
    });
    render(<App />);
    await settle();
    await click(screen.getByTestId("open-preferences-header"));
    expect(calls).toContain("validate_gemini_model");

    check.resolve({ isValid: false, suggestedReplacement: "gemini-2.5-flash" });
    await settle();
    fireEvent.change(screen.getByLabelText("Filename template"), {
      target: { value: "{title}-x" },
    });
    await click(button("Save changes"));

    expect(lastSaved()).toMatchObject({
      filenameTemplate: "{title}-x",
      geminiModel: "gemini-2.5-flash",
      geminiApiKey: "g-key",
    });
  });
});

describe("a profile keeps the online service address, model and key", () => {
  beforeEach(mockWindowsUserAgent);

  const ownService = {
    apiBaseUrl: "https://llm.example.test/v1",
    apiModel: "my-whisper",
    apiKey: "sk-own-provider",
  };

  /** A field every preset sets, to prove that the profile was really applied. */
  const presetWhisperModel = {
    simple: "base",
    quality: "large-v3",
    power: "large-v3",
  } as const;

  const profiles = ["simple", "quality", "power"] as const;

  for (const profile of profiles) {
    it(`through the setup guide: ${profile}`, async () => {
      mockBackend({
        load_settings: () =>
          settingsWith({
            ...ownService,
            onboardingCompleted: false,
            profileId: "custom",
            whisperModel: "tiny",
          }),
      });
      render(<App />);
      await openGuide();
      // The guide resets to its first step in an effect after it appears.
      await settle();

      await click(wizardButton("Next")); // welcome
      await click(screen.getByTestId(`onboarding-profile-${profile}`));
      await click(wizardButton("Next")); // profile

      expect(saved).toHaveLength(1);
      expect(saved[0]).toMatchObject({
        profileId: profile,
        whisperModel: presetWhisperModel[profile],
        ...ownService,
      });
    });

    it(`through Preferences with confirmation and Save: ${profile}`, async () => {
      mockBackend({
        load_settings: () =>
          settingsWith({ ...ownService, profileId: "custom", whisperModel: "tiny" }),
      });
      render(<App />);
      await settle();
      await click(screen.getByTestId("open-preferences-header"));

      await click(screen.getByTestId(`prefs-profile-${profile}`));
      await click(screen.getByTestId("prefs-profile-apply-confirm"));
      await click(button("Save changes"));

      expect(saved).toHaveLength(1);
      expect(saved[0]).toMatchObject({
        profileId: profile,
        whisperModel: presetWhisperModel[profile],
        ...ownService,
      });
    });
  }

  // A new user has the default address and model; no path through the guide
  // may leave them empty or changed.
  for (const profile of profiles) {
    it(`gives a new user working online values: ${profile}`, async () => {
      mockBackend({
        load_settings: () =>
          settingsWith({ onboardingCompleted: false, apiKey: "" }),
      });
      render(<App />);
      await openGuide();
      await settle();

      await click(wizardButton("Next")); // welcome
      await click(screen.getByTestId(`onboarding-profile-${profile}`));
      await click(wizardButton("Next")); // profile
      await click(wizardButton("Next")); // output
      await click(wizardButton("Next")); // tools
      if (profile !== "simple") {
        // Simple has no mode step; the others can still pick the online service.
        await click(within(wizard()).getByRole("radio", { name: /Cloud/ }));
        await click(wizardButton("Next")); // mode
        expect(within(wizard()).getByLabelText(/base URL/i)).toHaveValue(
          defaultAppSettings.apiBaseUrl,
        );
        fireEvent.change(
          wizard().querySelector<HTMLInputElement>('input[type="password"]')!,
          { target: { value: "sk-new-user" } },
        );
        await settle();
        await click(wizardButton("Next")); // engine
      }

      expect(lastSaved()).toMatchObject({
        profileId: profile,
        apiBaseUrl: "https://api.openai.com/v1",
        apiModel: "whisper-1",
        whisperModel: presetWhisperModel[profile],
        transcriptionMode: profile === "simple" ? "browserWhisper" : "httpApi",
      });
    });
  }

  /** Preferences opened on stored settings that follow the Quality preset. */
  async function openOnQuality() {
    mockBackend({
      load_settings: () =>
        settingsWith(applyPreset(settingsWith({ transcriptionMode: "httpApi" }), "quality")),
    });
    render(<App />);
    await settle();
    await click(screen.getByTestId("open-preferences-header"));
  }

  for (const [label, value, field] of [
    ["API base URL", ownService.apiBaseUrl, "apiBaseUrl"],
    ["API model name", ownService.apiModel, "apiModel"],
  ] as const) {
    it(`stays on the profile after editing: ${label}`, async () => {
      await openOnQuality();
      await showDepth("engine");

      fireEvent.change(screen.getByLabelText(label), { target: { value } });
      await settle();

      expect(screen.queryByTestId("prefs-profile-custom")).not.toBeInTheDocument();
      await click(button("Save changes"));
      expect(lastSaved()).toMatchObject({ profileId: "quality", [field]: value });
    });
  }

  it("still turns custom after editing a field the profile owns", async () => {
    await openOnQuality();
    await showDepth("essentials");

    await click(screen.getByLabelText(/WebVTT/));

    expect(screen.getByTestId("prefs-profile-custom")).toBeInTheDocument();
    await click(button("Save changes"));
    expect(lastSaved()).toMatchObject({ profileId: "custom", exportWebVtt: false });
  });
});

/** Card 70: "do not use yt-dlp settings files" is on unless the user turned it off. */
describe("the yt-dlp settings files option", () => {
  beforeEach(mockWindowsUserAgent);

  const ignoreConfigBox = () =>
    screen.getByRole<HTMLInputElement>("checkbox", { name: /yt-dlp settings files/i });

  async function openAdvancedPreferences() {
    await click(screen.getByTestId("open-preferences-header"));
    await showDepth("advanced");
  }

  it("is ticked for stored settings that do not have the field", async () => {
    mockBackend({
      load_settings: () => {
        const stored: Partial<AppSettings> = settingsWith({});
        delete stored.ytDlpIgnoreConfig;
        return stored;
      },
    });
    render(<App />);
    await settle();
    await openAdvancedPreferences();

    expect(ignoreConfigBox()).toBeChecked();
    expect(ignoreConfigBox()).toHaveAccessibleDescription(/other programs/i);
    await click(screen.getByTestId("preferences-close"));
    await switchLanguage("en");
    expect(lastSaved()?.ytDlpIgnoreConfig).toBe(true);
  });

  it("is saved when the user unticks it", async () => {
    mockBackend({ load_settings: () => settingsWith({ ytDlpIgnoreConfig: true }) });
    render(<App />);
    await settle();
    await openAdvancedPreferences();

    await click(ignoreConfigBox());
    expect(saved).toEqual([]);
    await click(button("Save changes"));

    expect(lastSaved()?.ytDlpIgnoreConfig).toBe(false);
  });

  it("stays off when other settings are saved", async () => {
    mockBackend({ load_settings: () => settingsWith({ ytDlpIgnoreConfig: false }) });
    render(<App />);
    await settle();

    await switchLanguage("en");
    await click(button(/^Subtitles/));
    await openAdvancedPreferences();
    expect(ignoreConfigBox()).not.toBeChecked();
    await showDepth("essentials");
    fireEvent.change(screen.getByLabelText("Filename template"), {
      target: { value: "{title}-x" },
    });
    await click(button("Save changes"));

    expect(saved).toHaveLength(3);
    expect(saved.map((s) => s.ytDlpIgnoreConfig)).toEqual([false, false, false]);
  });

  it("stays off when a download started earlier ends", async () => {
    const download = deferred<unknown>();
    mockBackend({
      load_settings: () => settingsWith({ ytDlpIgnoreConfig: true }),
      download_media_tools: () => download.promise,
    });
    render(<App />);
    await settle();
    await click(screen.getByTestId("open-preferences-header"));
    await mediaTools.start();

    await click(ignoreConfigBox());
    await click(button("Save changes"));
    download.resolve(mediaTools.result);
    await settle();

    expect(lastSaved()).toMatchObject({
      ...mediaTools.expected,
      ytDlpIgnoreConfig: false,
    });
  });
});

describe("the unread mark ends once the key is saved again", () => {
  async function openWithUnreadKey(handlers: Record<string, Handler> = {}) {
    mockBackend({
      load_settings: () =>
        settingsWith({
          transcriptionMode: "httpApi",
          unreadSecrets: ["apiKey", "hfToken"],
        }),
      ...handlers,
    });
    render(<App />);
    await settle();
    await click(screen.getByTestId("open-preferences-header"));
    await showDepth("engine");
  }

  async function saveKey(value: string) {
    fireEvent.change(apiKeyInput(), { target: { value } });
    await click(button("Save changes"));
  }

  it("clearing a key saved in this session deletes it", async () => {
    await openWithUnreadKey();

    await saveKey("sk-new");
    // The draft and the saved settings agree about the mark.
    expect(button("Save changes")).toBeDisabled();
    await saveKey("");

    expect(lastSaved()?.apiKey).toBe("");
    // A secret that was not saved again stays protected.
    expect(lastSaved()?.unreadSecrets).toEqual(["hfToken"]);
    expect(
      within(screen.getByTestId("preferences-sheet")).getByTestId("unread-secrets-notice"),
    ).not.toHaveTextContent("API key");
  });

  it("keeps the mark when saving the new key failed", async () => {
    let writes = 0;
    await openWithUnreadKey({
      save_settings: () => {
        if (++writes === 1) throw "credential store unavailable";
        return null;
      },
    });

    await saveKey("sk-new");
    // An empty key alone matches what is stored, so edit one more field.
    await showDepth("essentials");
    fireEvent.change(screen.getByLabelText("Filename template"), {
      target: { value: "{title}-x" },
    });
    await showDepth("engine");
    await saveKey("");

    expect(saved).toHaveLength(2);
    expect(lastSaved()?.apiKey).toBe("");
    expect(lastSaved()?.unreadSecrets).toEqual(["apiKey", "hfToken"]);
  });
});
