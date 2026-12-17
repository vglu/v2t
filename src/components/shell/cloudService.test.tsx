/**
 * Card 162 (ADR 0012): cloud recognition after OpenAI turns off `whisper-1`.
 * The ready choice of Groq, the notice for saved OpenAI settings in the settings
 * and in the result of a task, and the switch that clears the key.
 */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import App from "../../App";
import {
  CLOUD_PRESETS,
  GROQ,
  OPENAI,
  RETIRING_OPENAI_MODELS,
  presetChange,
  presetOf,
  switchToGroq,
  usesRetiringOpenAiModel,
} from "../../lib/cloudService";
import { row, settings as panelBase } from "../../lib/queueLifecycle/testPorts";
import en from "../../locales/en/settings.json";
import ru from "../../locales/ru/settings.json";
import uk from "../../locales/uk/settings.json";
import de from "../../locales/de/settings.json";
import es from "../../locales/es/settings.json";
import fr from "../../locales/fr/settings.json";
import pl from "../../locales/pl/settings.json";
import pt from "../../locales/pt/settings.json";
import { defaultAppSettings, type AppSettings } from "../../types/settings";
import type { QueueItem } from "../../types/queue";
import { QueuePanel } from "../QueuePanel";

/** The words of the card, exactly. */
const NOTICE =
  "OpenAI turns off this model on 26 February 2027. After that, cloud recognition through OpenAI gives text without phrase times. Switch to Groq (needs a Groq key) or to recognition on this computer.";

const OLD_KEY = "sk-old-openai-key";
const openai: Partial<AppSettings> = {
  transcriptionMode: "httpApi",
  apiBaseUrl: OPENAI.baseUrl,
  apiModel: "whisper-1",
  apiKey: OLD_KEY,
};

describe("the ready choices", () => {
  it("are Groq and OpenAI with the documented address and model", () => {
    expect(CLOUD_PRESETS.map((p) => p.id)).toEqual(["groq", "openai"]);
    expect(GROQ).toMatchObject({
      baseUrl: "https://api.groq.com/openai/v1",
      model: "whisper-large-v3-turbo",
    });
  });

  it("are the default of new settings, and the way of recognition is not touched", () => {
    expect(defaultAppSettings.apiBaseUrl).toBe(GROQ.baseUrl);
    expect(defaultAppSettings.apiModel).toBe(GROQ.model);
    expect(defaultAppSettings.apiKey).toBe("");
  });

  it.each([
    ["https://api.groq.com/openai/v1", "groq"],
    ["https://API.GROQ.com/openai/v1/", "groq"],
    ["https://api.openai.com/v1", "openai"],
    ["http://127.0.0.1:9000/v1", "custom"],
    ["", "custom"],
  ] as const)("name the saved address %s as %s", (apiBaseUrl, id) => {
    expect(presetOf({ apiBaseUrl })).toBe(id);
  });
});

describe("saved OpenAI settings with a model that is turned off", () => {
  it.each(RETIRING_OPENAI_MODELS)("%s is noticed", (apiModel) => {
    expect(usesRetiringOpenAiModel({ ...openai, apiModel } as AppSettings)).toBe(true);
  });

  it.each([
    ["gpt-transcribe", { apiModel: "gpt-transcribe" }],
    ["Groq", { apiBaseUrl: GROQ.baseUrl }],
    ["a service here", { apiBaseUrl: "http://127.0.0.1:9000/v1" }],
    ["recognition on this computer", { transcriptionMode: "localWhisper" as const }],
  ])("are not noticed: %s", (_name, patch) => {
    expect(usesRetiringOpenAiModel({ ...openai, ...patch } as AppSettings)).toBe(false);
  });

  it("switch to Groq in one save that also clears the key of another host", () => {
    expect(presetChange({ apiBaseUrl: OPENAI.baseUrl }, GROQ)).toEqual({
      apiBaseUrl: GROQ.baseUrl,
      apiModel: GROQ.model,
      apiKey: "",
    });
    expect(switchToGroq({ ...defaultAppSettings, ...openai })).toMatchObject({ apiKey: "" });
    // The same host keeps its key.
    expect(presetChange({ apiBaseUrl: GROQ.baseUrl }, GROQ)).toEqual({
      apiBaseUrl: GROQ.baseUrl,
      apiModel: GROQ.model,
    });
    // An address of the user's own also gives its key up.
    expect(presetChange({ apiBaseUrl: "http://127.0.0.1:9000/v1" }, GROQ).apiKey).toBe("");
  });
});

// ── The settings screen ──────────────────────────────────────────────────────

let file: AppSettings;
let saved: AppSettings[] = [];

function mockBackend(patch: Partial<AppSettings>) {
  file = { ...defaultAppSettings, outputDir: "C:\\Out", ...patch };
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

async function openAdvanced(patch: Partial<AppSettings> = {}) {
  mockBackend(patch);
  render(<App />);
  await settle();
  await click(screen.getByTestId("open-preferences-header"));
  await click(screen.getByTestId("settings-advanced-toggle"));
}

const setting = (key: string) => {
  const found = document.querySelector<HTMLElement>(`[data-setting="${key}"]`);
  if (!found) throw new Error(`no field ${key} on the screen`);
  return found;
};

beforeEach(() => {
  saved = [];
  localStorage.clear();
  vi.spyOn(window.navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Windows NT 10.0)");
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  vi.restoreAllMocks();
});

describe("the settings screen", () => {
  it("says the notice for saved OpenAI whisper-1 and changes nothing by itself", async () => {
    await openAdvanced(openai);
    const before = structuredClone(file);

    expect(screen.getByTestId("cloud-retiring-notice")).toHaveTextContent(NOTICE);
    expect(en.cloud.retiring_notice).toBe(NOTICE);
    expect(setting("cloudService")).toContainElement(screen.getByTestId("cloud-retiring-notice"));
    expect(within(setting("cloudService")).getByRole("combobox")).toHaveValue("openai");
    expect(screen.getByRole("button", { name: "Switch to Groq" })).toBeEnabled();
    // The address, the model and the key are as they were saved.
    expect(setting("apiBaseUrl").querySelector("input")).toHaveValue(OPENAI.baseUrl);
    expect(setting("apiModel").querySelector("input")).toHaveValue("whisper-1");
    expect(saved).toHaveLength(0);
    expect(file).toEqual(before);
  });

  it.each([
    ["Groq saved", { apiBaseUrl: GROQ.baseUrl, apiModel: GROQ.model }],
    ["gpt-transcribe saved", { apiModel: "gpt-transcribe" }],
    ["recognition on this computer", { transcriptionMode: "localWhisper" as const }],
  ])("has no notice when %s", async (_name, patch) => {
    await openAdvanced({ ...openai, ...patch });
    expect(screen.queryByTestId("cloud-retiring-notice")).toBeNull();
    expect(saved).toHaveLength(0);
  });

  it("offers Groq and OpenAI, with Groq shown for new settings", async () => {
    await openAdvanced({ apiKey: "" });
    const choice = within(setting("cloudService")).getByRole("combobox") as HTMLSelectElement;
    expect([...choice.options].map((o) => o.value)).toEqual(["groq", "openai"]);
    expect(choice).toHaveValue("groq");
    expect(saved).toHaveLength(0);
  });

  it("switches to Groq in one save and takes the old key away", async () => {
    await openAdvanced({ ...openai, language: "ru", filenameTemplate: "mine.{ext}" });
    const before = structuredClone(file);

    await click(screen.getByRole("button", { name: "Switch to Groq" }));

    expect(saved).toHaveLength(1);
    expect(saved[0]).toEqual({
      ...before,
      apiBaseUrl: GROQ.baseUrl,
      apiModel: GROQ.model,
      apiKey: "",
    });
    expect(JSON.stringify(saved)).not.toContain(OLD_KEY);
    expect(screen.queryByTestId("cloud-retiring-notice")).toBeNull();
    expect(within(setting("cloudService")).getByRole("combobox")).toHaveValue("groq");
    // The job cannot start before the user enters the new key.
    expect(setting("apiKey").querySelector("input")).toHaveValue("");
  });

  it("chooses OpenAI from Groq with the key given up as well", async () => {
    await openAdvanced({ apiBaseUrl: GROQ.baseUrl, apiModel: GROQ.model, apiKey: "gsk-groq" });
    fireEvent.change(within(setting("cloudService")).getByRole("combobox"), {
      target: { value: "openai" },
    });
    await settle();
    expect(saved).toHaveLength(1);
    expect(saved[0]).toMatchObject({ apiBaseUrl: OPENAI.baseUrl, apiModel: "whisper-1", apiKey: "" });
    expect(JSON.stringify(saved)).not.toContain("gsk-groq");
  });

  it("types an address of one's own without touching the key", async () => {
    await openAdvanced({ apiKey: "own-key" });
    const control = setting("apiBaseUrl").querySelector("input")!;
    fireEvent.change(control, { target: { value: "https://example.test/v1" } });
    fireEvent.blur(control);
    await settle();
    expect(saved[0]).toMatchObject({ apiBaseUrl: "https://example.test/v1", apiKey: "own-key" });
    expect(within(setting("cloudService")).getByRole("combobox")).toHaveValue("custom");
  });
});

// ── The result of a task ─────────────────────────────────────────────────────

describe("the result of a task", () => {
  const PATH = "C:\\Out\\first.txt";
  let stored: QueueItem[] = [];

  async function openResult(settings: AppSettings, onSwitchToGroq?: () => void) {
    stored = [row("first", "done", "done", { transcriptPath: PATH, madeBy: "cloud" })];
    mockWindows("main");
    mockIPC((cmd) => {
      if (cmd === "load_ui_queue_state") return { items: stored, disk: {} };
      if (cmd === "read_record_text") return "Hello there.";
      return null;
    });
    render(
      <QueuePanel settings={settings} readinessComplete={true} onSwitchToGroq={onSwitchToGroq} />,
    );
    await settle();
    const feed = screen.getByRole("complementary", { name: "Records" });
    fireEvent.click(within(feed).getByRole("button", { name: /first/ }));
    await settle();
  }

  const openAiPanel = { ...panelBase, ...openai } as AppSettings;

  it("says the notice with the button that switches", async () => {
    const switchTo = vi.fn();
    await openResult(openAiPanel, switchTo);

    expect(screen.getByTestId("cloud-retiring-notice")).toHaveTextContent(NOTICE);
    await click(screen.getByRole("button", { name: "Switch to Groq" }));
    expect(switchTo).toHaveBeenCalledTimes(1);
  });

  it.each([
    ["Groq", { ...panelBase, ...openai, apiBaseUrl: GROQ.baseUrl, apiModel: GROQ.model }],
    ["gpt-transcribe", { ...panelBase, ...openai, apiModel: "gpt-transcribe" }],
    ["this computer", { ...panelBase, ...openai, transcriptionMode: "localWhisper" }],
  ])("says nothing when the settings use %s", async (_name, panel) => {
    await openResult(panel as AppSettings, vi.fn());
    expect(screen.queryByTestId("cloud-retiring-notice")).toBeNull();
  });
});

describe("the words", () => {
  const keys = [
    "retiring_notice",
    "switch_groq",
    "preset_label",
    "preset_groq",
    "preset_openai",
    "preset_custom",
    "preset_hint",
  ] as const;

  it.each([
    ["ru", ru],
    ["uk", uk],
    ["de", de],
    ["es", es],
    ["fr", fr],
    ["pl", pl],
    ["pt", pt],
  ])("are in %s, translated and with the service names kept", (lang, words) => {
    for (const key of keys) {
      expect(words.cloud[key], `${lang}.${key}`).toBeTruthy();
    }
    expect(words.cloud.retiring_notice).not.toBe(NOTICE);
    expect(words.cloud.retiring_notice).toMatch(/OpenAI/);
    expect(words.cloud.retiring_notice).toMatch(/Groq/);
    expect(words.cloud.retiring_notice).toMatch(/2027/);
    expect(words.cloud.switch_groq).toMatch(/Groq/);
  });
});
