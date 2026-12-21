/**
 * Card 202: the remembered choices about the result, through the real <App/>.
 * Only the Tauri transport is replaced, so a save goes through the chain of the app.
 */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import App from "../../App";
import { defaultAppSettings, type AppSettings } from "../../types/settings";

/** What the file holds: `load_settings` answers it, `save_settings` replaces it. */
let file: AppSettings;
let saved: AppSettings[] = [];

function mockBackend(patch: Partial<AppSettings> = {}) {
  file = {
    ...defaultAppSettings,
    outputDir: "C:\\Out",
    geminiApiKey: "made-up-gemini",
    briefProvider: "gemini",
    briefProviderPrivacyAcknowledged: true,
    ...patch,
  };
  mountBackend();
}

/** The same file again: what a restart finds. */
function mountBackend() {
  mockWindows("main");
  mockIPC((cmd, args) => {
    if (cmd === "load_settings") return structuredClone(file);
    if (cmd === "save_settings") {
      file = structuredClone((args as { settings: AppSettings }).settings);
      saved.push(file);
      return null;
    }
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
  render(<App />);
  await settle();
}

/** A restart: the window is gone, the settings file stays. */
async function restart() {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  mountBackend();
  await start();
}

const radio = (name: string) => screen.getByRole("radio", { name }) as HTMLInputElement;
const chip = (id: string) => screen.getByTestId(`output-chip-${id}`);
/** Card 206: the switches are in the "What to save" menu; it is opened first. */
const openSaveMenu = () => click(screen.getByRole("button", { name: /What to save/ }));
const setting = (key: string) => {
  const found = document.querySelector<HTMLElement>(`[data-setting="${key}"]`);
  if (!found) throw new Error(`no field ${key} on the screen`);
  return found;
};

beforeEach(() => {
  saved = [];
  localStorage.clear();
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

describe("the mode of adding is remembered", () => {
  it("is written to generateBrief when the radio is changed", async () => {
    mockBackend();
    await start();
    expect(radio("Get text").checked).toBe(true);

    await click(radio("Summary"));
    expect(saved[saved.length - 1]?.generateBrief).toBe(true);

    await click(radio("Get text"));
    expect(saved[saved.length - 1]?.generateBrief).toBe(false);
  });

  it("comes back after a restart", async () => {
    mockBackend();
    await start();
    await click(radio("Summary"));
    expect(file.generateBrief).toBe(true);

    await restart();
    expect(radio("Summary").checked).toBe(true);
    expect(radio("Get text").checked).toBe(false);
  });

  it("does not save when the same mode is chosen again", async () => {
    mockBackend();
    await start();
    await click(radio("Get text"));
    expect(saved).toHaveLength(0);
  });
});

describe("what to save is one object", () => {
  it("a switch of the screen is the same switch in Settings", async () => {
    mockBackend();
    await start();
    await openSaveMenu();
    await click(chip("video"));
    expect(file.keepDownloadedVideo).toBe(true);

    await click(screen.getByTestId("open-preferences-header"));
    await click(screen.getByTestId("settings-advanced-toggle"));
    expect(within(setting("keepDownloadedVideo")).getByRole("checkbox")).toBeChecked();
    expect(within(setting("keepDownloadedAudio")).getByRole("checkbox")).not.toBeChecked();
  });

  it("a switch of Settings is the same switch on the screen", async () => {
    mockBackend({ keepMediaInfo: true, keepDownloadedAudio: true });
    await start();
    await openSaveMenu();
    expect(chip("info")).toBeChecked();
    expect(chip("audio")).toBeChecked();
    expect(chip("video")).not.toBeChecked();
  });
});
