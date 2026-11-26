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
      return null;
    }
    const handler = handlers[cmd];
    if (handler) return handler((args ?? {}) as Record<string, unknown>);
    if (cmd === "load_ui_queue" || cmd === "list_whisper_models") return [];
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

    await click(button(/^VTT/));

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
    await click(button(/^VTT/));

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
    await screen.findByTestId("onboarding-wizard");
    // The guide resets to its first step in an effect after it appears.
    await settle();
    await click(wizardButton("Next"));
    await click(screen.getByTestId("onboarding-profile-power"));
    await click(wizardButton("Next"));
    await click(wizardButton("Next"));
  }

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
