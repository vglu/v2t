/**
 * Card 206: the screen "New record", through the real <App/>. Only the Tauri
 * transport is replaced. The remembered mode itself is covered by the card 202
 * tests (resultPreferences.test.tsx); here the screen around it.
 */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import App from "../../App";
import { defaultAppSettings, type AppSettings } from "../../types/settings";

let file: AppSettings;

function mockBackend(patch: Partial<AppSettings> = {}) {
  file = {
    ...defaultAppSettings,
    outputDir: "C:\\Out",
    transcriptionMode: "browserWhisper",
    onboardingCompleted: true,
    geminiApiKey: "made-up-gemini",
    briefProvider: "gemini",
    briefProviderPrivacyAcknowledged: true,
    ...patch,
  };
  mockWindows("main");
  mockIPC((cmd, args) => {
    if (cmd === "load_settings") return structuredClone(file);
    if (cmd === "save_settings") {
      file = structuredClone((args as { settings: AppSettings }).settings);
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
async function typeLinks(...links: string[]) {
  fireEvent.change(screen.getByTestId("url-input"), { target: { value: links.join("\n") } });
  await settle();
}

const radio = (name: string) => screen.getByRole("radio", { name }) as HTMLInputElement;
const startButton = () => screen.getByTestId("start-queue");
const saveMenu = () => screen.getByRole("button", { name: /What to save/ });
async function openMenu() {
  await click(saveMenu());
}
const setting = (key: string) => {
  const found = document.querySelector<HTMLElement>(`[data-setting="${key}"]`);
  if (!found) throw new Error(`no field ${key} on the screen`);
  return found;
};

beforeEach(() => localStorage.clear());
afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

describe("one radio chooses the mode", () => {
  it("has the two ways in one group and no summary plaque among the formats", async () => {
    mockBackend();
    await start();
    expect(screen.getAllByRole("radio")).toHaveLength(2);
    expect(radio("Get text").checked).toBe(true);
    expect(screen.queryByTestId("output-chip-brief")).toBeNull();
    // The old plaque was a toggle button called "Summary" in the bar of formats.
    const bar = screen.getByTestId("batch-profile-bar");
    expect(within(bar).queryByRole("button", { name: "Summary" })).toBeNull();
    expect(within(bar).queryByRole("button", { name: "FDD" })).toBeNull();
  });

  it("tells about the summary service only in the mode Summary", async () => {
    mockBackend();
    await start();
    await typeLinks("https://example.com/a");
    expect(screen.getByTestId("send-line")).not.toHaveTextContent(/summary/i);

    await click(radio("Summary"));
    expect(screen.getByTestId("send-line")).toHaveTextContent(/summary/i);

    await click(radio("Get text"));
    expect(screen.getByTestId("send-line")).not.toHaveTextContent(/summary/i);
  });
});

describe("What to save is one menu", () => {
  it("has the text that cannot be turned off and the switches of Settings", async () => {
    mockBackend({ keepMediaInfo: true });
    await start();
    expect(screen.queryByTestId("output-chip-video")).toBeNull();
    await openMenu();
    const txt = screen.getByRole("checkbox", { name: /Text \(\.txt\)/ });
    expect(txt).toBeChecked();
    expect(txt).toBeDisabled();
    expect(screen.getByTestId("output-chip-info")).toBeChecked();
    expect(screen.getByTestId("output-chip-video")).not.toBeChecked();
  });

  it("a switch of the menu is the same switch in Settings, and back", async () => {
    mockBackend();
    await start();
    await openMenu();
    await click(screen.getByTestId("output-chip-video"));
    expect(file.keepDownloadedVideo).toBe(true);

    await click(screen.getByTestId("open-preferences-header"));
    await click(screen.getByTestId("settings-advanced-toggle"));
    const box = within(setting("keepDownloadedVideo")).getByRole("checkbox");
    expect(box).toBeChecked();
    await click(box);
    expect(file.keepDownloadedVideo).toBe(false);
  });

  it.each([
    ["vtt", "exportWebVtt"],
    ["video", "keepDownloadedVideo"],
    ["audio", "keepDownloadedAudio"],
    ["info", "keepMediaInfo"],
  ] as const)("the %s switch writes only its own field, on and off, and not the mode", async (id, field) => {
    for (const mode of [false, true]) {
      cleanup();
      clearMocks();
      mockBackend({ generateBrief: mode, exportWebVtt: false });
      await start();
      await openMenu();
      const before = structuredClone(file);
      await click(screen.getByTestId(`output-chip-${id}`));
      expect(file[field]).toBe(true);
      await click(screen.getByTestId(`output-chip-${id}`));
      expect(file[field]).toBe(false);
      // Nothing else changed: not the mode, not the other switches.
      expect(file).toEqual(before);
      expect(file.generateBrief).toBe(mode);
    }
  });

  it("closes with Escape and gives the focus back to its button", async () => {
    mockBackend();
    await start();
    await openMenu();
    fireEvent.keyDown(screen.getByTestId("output-chip-video"), { key: "Escape" });
    await settle();
    expect(screen.queryByTestId("output-chip-video")).toBeNull();
    expect(document.activeElement).toBe(saveMenu());
  });
});

describe("the main button keeps its words", () => {
  it("says Get text with nothing, one link or the mode switched", async () => {
    mockBackend();
    await start();
    expect(startButton()).toHaveTextContent(/^Get text$/);
    await typeLinks("https://example.com/a");
    expect(startButton()).toHaveTextContent(/^Get text$/);
  });

  it("says Get summary in the mode Summary, with nothing or one link", async () => {
    mockBackend({ generateBrief: true });
    await start();
    expect(startButton()).toHaveTextContent(/^Get summary$/);
    await typeLinks("https://example.com/a");
    expect(startButton()).toHaveTextContent(/^Get summary$/);
  });

  it("puts a number only for a batch", async () => {
    mockBackend();
    await start();
    await typeLinks("https://example.com/a", "https://example.com/b");
    expect(startButton()).toHaveTextContent(/^Get texts \(2\)$/);
    await click(radio("Summary"));
    expect(startButton()).toHaveTextContent(/^Get summaries \(2\)$/);
  });
});

describe("Only add stays", () => {
  it("is a button beside the start, once there is a link", async () => {
    mockBackend();
    await start();
    expect(screen.queryByTestId("add-urls")).toBeNull();
    await typeLinks("https://example.com/a");
    expect(screen.getByTestId("add-urls")).toHaveTextContent("Only add");
    expect(startButton().parentElement).toBe(screen.getByTestId("add-urls").parentElement);
  });
});

describe("no filler under the title", () => {
  it("has no line that repeats the title", async () => {
    mockBackend();
    await start();
    expect(screen.queryByText(/the voice lands on the page/i)).toBeNull();
  });
});
