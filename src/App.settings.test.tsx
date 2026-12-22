/**
 * Settings data flow of the application (card 110). The old window with its draft,
 * "Save changes", the setup guide and the profiles is gone; what lives on is
 * tested here through the settings screen, which saves one field at a time
 * on top of the file as it is now (ADR 0002). Every field is covered one by one
 * in `shell/settingsAdvanced.test.tsx`.
 */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import App from "./App";
import { storedState } from "./lib/queueLifecycle/testPorts";
import en from "./locales/en/settings.json";
import { defaultAppSettings, type AppSettings } from "./types/settings";

const LOAD_ERROR =
  "Invalid settings JSON: EOF\nSettings file: C:\\cfg\\settings.json\nCopy of the previous version: C:\\cfg\\settings.json.bak";

type Handler = (args: Record<string, unknown>) => unknown;

let saved: AppSettings[] = [];
let calls: string[] = [];
let file: AppSettings;

const lastSaved = (): AppSettings | undefined => saved[saved.length - 1];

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

function mockBackend(handlers: Record<string, Handler>) {
  mockWindows("main");
  mockIPC((cmd, args) => {
    calls.push(cmd);
    if (cmd === "save_settings") {
      // A test may fail the write (card 53: a failed Save leaves the file as it was).
      const written = structuredClone((args as { settings: AppSettings }).settings);
      saved.push(written);
      handlers.save_settings?.((args ?? {}) as Record<string, unknown>);
      file = written;
      return null;
    }
    const handler = handlers[cmd];
    if (handler) return handler((args ?? {}) as Record<string, unknown>);
    if (cmd === "check_dependencies") {
      return { ffmpegFound: true, ytDlpFound: true, whisperCliFound: true, whisperModelReady: true };
    }
    if (cmd === "load_ui_queue_state") return { items: [], disk: {} };
    if (cmd === "list_whisper_models") return [];
    if (cmd === "list_send_consents") return [];
    if (cmd === "default_documents_dir") return "C:\\Docs";
    return null;
  });
}

const stored = (patch: Partial<AppSettings> = {}) => {
  file = settingsWith(patch);
  return { load_settings: () => structuredClone(file) };
};

async function settle() {
  await act(async () => {
    await new Promise((r) => setTimeout(r, 30));
  });
}

async function click(element: HTMLElement) {
  fireEvent.click(element);
  await settle();
}

/** The Subtitles switch lives in the "What to save" menu (card 206): open it, then press the box. */
async function toggleSubtitles() {
  const menu = document.querySelector<HTMLElement>(".save-menu > button");
  if (!menu) throw new Error("no What to save menu");
  await click(menu);
  await click(screen.getByTestId("output-chip-vtt"));
}

async function openAdvanced() {
  await click(screen.getByTestId("open-preferences-header"));
  await click(screen.getByTestId("settings-advanced-toggle"));
}

/** Turn on a switch of the settings screen. */
async function tick(key: string) {
  const field = document.querySelector<HTMLElement>(`[data-setting="${key}"]`);
  if (!field) throw new Error(`no field ${key} on the screen`);
  await click(within(field).getByRole("checkbox"));
}

/** The language of the interface is chosen on the settings screen (card 204: it left the header). */
async function switchLanguage(value: string) {
  let field = document.querySelector<HTMLElement>('[data-setting="uiLanguage"]');
  if (!field) {
    await click(screen.getByTestId("open-preferences-header"));
    field = document.querySelector<HTMLElement>('[data-setting="uiLanguage"]');
  }
  fireEvent.change(within(field!).getByRole("combobox"), { target: { value } });
  await settle();
}

beforeEach(() => {
  saved = [];
  calls = [];
  localStorage.clear();
  // Components are downloaded on Windows only.
  vi.spyOn(window.navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Windows NT 10.0)");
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
    await settle();
    expect(screen.getByRole("alert")).toHaveTextContent("C:\\cfg\\settings.json");
    expect(screen.getByRole("button", { name: /retry/i })).toBeInTheDocument();
  });

  it("does not save from the language switcher or from the settings screen", async () => {
    mockBackend(failingLoad);
    render(<App />);
    await settle();

    await switchLanguage("en");
    await openAdvanced();
    await tick("keepDownloadedVideo");

    expect(saved).toEqual([]);
  });

  it("does not save from the queue output chips", async () => {
    mockBackend(failingLoad);
    render(<App />);
    await settle();

    await toggleSubtitles();

    expect(saved).toEqual([]);
  });

  it("does not save while settings are still loading", async () => {
    mockBackend({ load_settings: () => new Promise(() => {}) });
    render(<App />);
    await settle();

    await switchLanguage("de");
    await toggleSubtitles();

    expect(saved).toEqual([]);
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

  it("Retry loads the settings, and saving works with them", async () => {
    let attempts = 0;
    mockBackend({
      load_settings: () => {
        attempts += 1;
        if (attempts === 1) throw LOAD_ERROR;
        return settingsWith({ apiKey: "made-up-key" });
      },
    });
    render(<App />);
    await settle();
    await click(screen.getByRole("button", { name: /retry/i }));

    await switchLanguage("en");

    expect(saved[saved.length - 1]).toMatchObject({ uiLanguage: "en", apiKey: "made-up-key" });
  });
});

describe("a change of one field is built on the file as it is now (ADR 0002)", () => {
  it("keeps a key changed elsewhere since the settings were read", async () => {
    mockBackend(stored({ apiKey: "old-key" }));
    render(<App />);
    await settle();
    await openAdvanced();
    // Something else (a download, another window) saved a new key meanwhile.
    file = { ...file, apiKey: "new-key" };

    await tick("keepDownloadedVideo");

    expect(saved[saved.length - 1]).toMatchObject({ keepDownloadedVideo: true, apiKey: "new-key" });
  });

  it("a language change keeps the other fields of the file", async () => {
    mockBackend(stored({ apiKey: "made-up-key", filenameTemplate: "{title}" }));
    render(<App />);
    await settle();

    await switchLanguage("uk");

    expect(saved[saved.length - 1]).toMatchObject({
      uiLanguage: "uk",
      apiKey: "made-up-key",
      filenameTemplate: "{title}",
    });
  });
});

describe("keys the credential store could not read", () => {
  it("tells the user", async () => {
    mockBackend(stored({ unreadSecrets: ["apiKey"] }));
    render(<App />);
    await settle();
    expect(screen.getByTestId("unread-secrets-notice")).toBeInTheDocument();
  });

  it("shows no notice when every key was read", async () => {
    mockBackend(stored());
    render(<App />);
    await settle();
    expect(screen.queryByTestId("unread-secrets-notice")).toBeNull();
  });
});

describe("a deprecated Gemini model replaced at startup", () => {
  it("is saved with the new name", async () => {
    mockBackend({
      ...stored({ visionMode: "gemini", geminiApiKey: "made-up", geminiModel: "gemini-old" }),
      validate_gemini_model: () => ({ isValid: false, suggestedReplacement: "gemini-new" }),
    });
    render(<App />);
    await settle();

    expect(saved[saved.length - 1]).toMatchObject({ geminiModel: "gemini-new" });
  });
});

describe("the application has no profiles and no wizard", () => {
  it("does not open a setup guide for stored settings that never finished one", async () => {
    mockBackend(stored({ onboardingCompleted: false }));
    render(<App />);
    await settle();
    expect(screen.queryByTestId("onboarding-wizard")).toBeNull();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("writes the profile id of an old file back as it was", async () => {
    mockBackend(stored({ profileId: "quality" }));
    render(<App />);
    await settle();
    await switchLanguage("en");
    expect(saved[saved.length - 1]).toMatchObject({ profileId: "quality" });
  });
});

describe("a new installation: the results folder falls back to Documents (open question H of card 110)", () => {
  // Pins what the code does today. `onboardingCompleted` stays false for a new person for good
  // (nothing sets it any more), so an empty folder is replaced by Documents at every launch.
  it("fills an empty results folder with Documents while onboardingCompleted is false", async () => {
    mockBackend(stored({ outputDir: null, onboardingCompleted: false }));
    render(<App />);
    await settle();
    // A whole-file save (the remembered mode); the language field writes only its own key.
    await click(screen.getByRole("radio", { name: "Summary" }));
    expect(lastSaved()).toMatchObject({ outputDir: "C:\\Docs", onboardingCompleted: false });
  });

  it("leaves an empty results folder alone once onboardingCompleted is true", async () => {
    mockBackend(stored({ outputDir: null, onboardingCompleted: true }));
    render(<App />);
    await settle();
    await switchLanguage("en");
    expect(lastSaved()?.outputDir ?? null).toBeNull();
  });
});

describe("the yt-dlp settings files option", () => {
  const ignoreConfigBox = () =>
    within(document.querySelector<HTMLElement>('[data-setting="ytDlpIgnoreConfig"]')!).getByRole<HTMLInputElement>(
      "checkbox",
      { name: /yt-dlp settings files/i },
    );

  it("is ticked for stored settings that do not have the field", async () => {
    mockBackend({
      load_settings: () => {
        const old: Partial<AppSettings> = settingsWith({});
        delete old.ytDlpIgnoreConfig;
        return old;
      },
    });
    render(<App />);
    await settle();
    await openAdvanced();

    expect(ignoreConfigBox()).toBeChecked();
    expect(ignoreConfigBox()).toHaveAccessibleDescription(/other programs/i);
    await switchLanguage("en");
    expect(lastSaved()?.ytDlpIgnoreConfig).toBe(true);
  });

  it("is saved when the user unticks it", async () => {
    mockBackend(stored({ ytDlpIgnoreConfig: true }));
    render(<App />);
    await settle();
    await openAdvanced();

    await click(ignoreConfigBox());

    expect(lastSaved()?.ytDlpIgnoreConfig).toBe(false);
  });

  it("stays off when other settings are saved", async () => {
    mockBackend(stored({ ytDlpIgnoreConfig: false }));
    render(<App />);
    await settle();

    await switchLanguage("en");
    await toggleSubtitles();
    await openAdvanced();
    expect(ignoreConfigBox()).not.toBeChecked();
    await tick("keepDownloadedVideo");

    expect(saved).toHaveLength(3);
    expect(saved.map((s) => s.ytDlpIgnoreConfig)).toEqual([false, false, false]);
  });

  it("stays off when a download started earlier ends", async () => {
    const download = deferred<unknown>();
    mockBackend({
      ...stored({ ytDlpIgnoreConfig: true }),
      ...pendingDownload(download.promise),
    });
    render(<App />);
    await settle();
    await startDownload();
    await openAdvanced();

    await click(ignoreConfigBox());
    download.resolve(null);
    await settle();

    expect(lastSaved()?.ytDlpIgnoreConfig).toBe(false);
    expect(file.ytDlpIgnoreConfig).toBe(false);
  });
});

/** Press "Download" in the row of ffmpeg on the screen of components, then go back (card 215). */
async function startDownload() {
  await click(screen.getByTestId("open-components"));
  await click(
    within(screen.getByTestId("component-ffmpeg")).getByRole("button", {
      name: new RegExp(`^${en.components.action.download}`),
    }),
  );
  await click(screen.getByTestId("components-back"));
}

/** A component that is not there yet, whose download the test finishes. */
function pendingDownload(answer: Promise<unknown>): Record<string, Handler> {
  const MB = 1024 * 1024;
  const missing = {
    name: "ffmpeg", installed: null, previous: null, available: "1.0", updateAvailable: true,
    compatible: true, busy: false, source: null, activeVersion: null, error: null,
    sizeBytes: 10 * MB, diskBytes: 0,
  };
  return {
    check_dependencies: () => ({ ffmpegFound: false, ytDlpFound: true, whisperCliFound: true, whisperModelReady: true }),
    components_statuses: () => [missing],
    models_statuses: () => [],
    components_update: () => answer,
  };
}

describe("a key saved while a component downloads", () => {
  it("is not lost when the download ends", async () => {
    const download = deferred<unknown>();
    mockBackend({
      ...stored({ transcriptionMode: "httpApi", apiKey: "" }),
      ...pendingDownload(download.promise),
    });
    render(<App />);
    await settle();
    await startDownload();
    await openAdvanced();
    expect(calls).toContain("components_update");

    const box = document.querySelector<HTMLElement>('[data-setting="apiKey"]')!;
    const input = box.querySelector<HTMLInputElement>("input")!;
    fireEvent.change(input, { target: { value: "sk-typed-meanwhile" } });
    fireEvent.blur(input);
    await settle();
    expect(lastSaved()?.apiKey).toBe("sk-typed-meanwhile");
    const before = saved.length;

    download.resolve(null);
    await settle();

    // Whatever is written after the download keeps the key.
    expect(saved.slice(before).every((s) => s.apiKey === "sk-typed-meanwhile")).toBe(true);
    expect(file.apiKey).toBe("sk-typed-meanwhile");
  });
});

describe("REST token: a write that overlaps a new token", () => {
  const rest = (token: string) => ({
    apiServer: { enabled: true, port: 8788, bearerToken: token, webhookAllowedHosts: [], allowedFolders: [] },
  });
  const info = () => ({
    ...file.apiServer,
    running: true,
    baseUrl: `http://127.0.0.1:${file.apiServer.port}`,
  });
  const setPort = (value: string) => {
    const port = within(document.querySelector<HTMLElement>('[data-setting="apiServer"]')!).getByRole("spinbutton");
    fireEvent.change(port, { target: { value } });
    fireEvent.blur(port);
  };
  const newToken = () =>
    click(
      within(document.querySelector<HTMLElement>('[data-setting="apiServer"]')!).getByRole("button", {
        name: "New token",
      }),
    );

  it("keeps the new token when a port is saved while it is being made", async () => {
    const regenerate = deferred<void>();
    mockBackend({
      ...stored(rest("old-token")),
      get_api_server_info: info,
      api_server_apply: info,
      api_server_regenerate_token: async () => {
        // Rust writes the token first, and only then answers.
        file = { ...file, apiServer: { ...file.apiServer, bearerToken: "new-token" } };
        await regenerate.promise;
        return info();
      },
    });
    render(<App />);
    await settle();
    await openAdvanced();

    await newToken();
    expect(calls).toContain("api_server_regenerate_token");
    setPort("9999");
    await settle();
    // The write waits for the operation in front of it.
    expect(saved).toHaveLength(0);

    await act(async () => regenerate.resolve());
    await settle();

    expect(lastSaved()?.apiServer).toMatchObject({ port: 9999, bearerToken: "new-token" });
    await switchLanguage("de");
    expect(lastSaved()?.apiServer.bearerToken).toBe("new-token");
  });

  it("keeps the new token when the write that overlapped it fails", async () => {
    const regenerate = deferred<void>();
    mockBackend({
      ...stored(rest("old-token")),
      get_api_server_info: info,
      api_server_apply: info,
      api_server_regenerate_token: async () => {
        file = { ...file, apiServer: { ...file.apiServer, bearerToken: "new-token" } };
        await regenerate.promise;
        return info();
      },
      save_settings: () => {
        throw new Error("disk full");
      },
    });
    render(<App />);
    await settle();
    await openAdvanced();

    await newToken();
    setPort("9999");
    await settle();
    await act(async () => regenerate.resolve());
    await settle();

    // The failed write is said at the field and changed nothing on disk.
    expect(file.apiServer).toMatchObject({ port: 8788, bearerToken: "new-token" });
    expect(screen.getByTestId("rest-token")).toHaveValue("new-token");
  });
});

describe("'Use Firefox' on the settings screen", () => {
  it("writes the browser fields and nothing else", async () => {
    mockBackend({
      ...stored({ cookiesFromBrowser: "chrome", cookiesProfile: "Default", apiKey: "made-up-key" }),
      detect_browser_profiles: () => ({ found: true, profiles: [] }),
      check_youtube_signin: () => "botCheck",
    });
    render(<App />);
    await settle();
    await click(screen.getByTestId("open-preferences-header"));
    const before = structuredClone(file);

    await click(within(screen.getByTestId("youtube-signin")).getByRole("button", { name: "Check" }));
    await click(screen.getByRole("button", { name: "Use Firefox" }));

    expect(saved).toHaveLength(1);
    expect(saved[0]).toEqual({ ...before, cookiesFromBrowser: "firefox", cookiesProfile: null });
  });
});
