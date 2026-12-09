/**
 * Settings data flow of the application (card 110). The old window with its draft,
 * "Save changes", the setup guide and the profiles is gone; what lives on is
 * tested here through the settings screen, which saves one field at a time
 * on top of the file as it is now (ADR 0002). Every field is covered one by one
 * in `shell/settingsAdvanced.test.tsx`.
 */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import App from "./App";
import { defaultAppSettings, type AppSettings } from "./types/settings";

const LOAD_ERROR =
  "Invalid settings JSON: EOF\nSettings file: C:\\cfg\\settings.json\nCopy of the previous version: C:\\cfg\\settings.json.bak";

type Handler = (args: Record<string, unknown>) => unknown;

let saved: AppSettings[] = [];
let file: AppSettings;

function settingsWith(patch: Partial<AppSettings>): AppSettings {
  return { ...defaultAppSettings, outputDir: "C:\\Out", ...patch };
}

function mockBackend(handlers: Record<string, Handler>) {
  mockWindows("main");
  mockIPC((cmd, args) => {
    if (cmd === "save_settings") {
      file = structuredClone((args as { settings: AppSettings }).settings);
      saved.push(file);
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

async function switchLanguage(value: string) {
  fireEvent.change(screen.getByTestId("header-language-switcher"), { target: { value } });
  await settle();
}

beforeEach(() => {
  saved = [];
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

  it("does not save while settings are still loading", async () => {
    mockBackend({ load_settings: () => new Promise(() => {}) });
    render(<App />);
    await settle();

    await switchLanguage("de");

    expect(saved).toEqual([]);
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
