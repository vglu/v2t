/**
 * Card 103: the advanced level of the settings screen for recognition, results,
 * links, speakers and summaries. The real <App/> with a replaced Tauri transport.
 */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import App from "../../App";
import en from "../../locales/en/settings.json";
import ru from "../../locales/ru/settings.json";
import uk from "../../locales/uk/settings.json";
import { SETTINGS_CATALOG, type SettingsGroup } from "../../lib/settingsCatalog";
import { defaultAppSettings, type AppSettings } from "../../types/settings";

let file: AppSettings;
let saved: AppSettings[] = [];

type Words = Record<string, string>;
const words = en.screen as unknown as { reason: Words; paid: Words; old_settings: string };
const catalog = en.catalog as unknown as Record<string, { label: string; hint: string }>;

const GROUPS: SettingsGroup[] = ["recognition", "result", "download", "speakers", "summary"];

function mockBackend(patch: Partial<AppSettings>) {
  file = {
    ...defaultAppSettings,
    outputDir: "C:\\Out",
    apiKey: "made-up-api-key",
    geminiApiKey: "made-up-gemini",
    hfToken: "made-up-hf",
    briefApiKey: "made-up-brief",
    ...patch,
  };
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
    if (cmd === "list_whisper_models") {
      return ["base", "small", "large-v3"].map((id) => ({
        id,
        fileName: `ggml-${id}.bin`,
        sizeMib: 100,
      }));
    }
    if (cmd === "list_send_consents") return [];
    if (cmd === "default_documents_dir") return "C:\\Docs";
    if (cmd === "detect_browser_profiles") {
      return { found: true, profiles: [{ id: "ab12.blog", name: "blog" }] };
    }
    if (cmd === "plugin:dialog|open") return "C:\\Picked";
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
  // `whisperAcceleration` is offered on Windows only.
  vi.spyOn(window.navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Windows NT 10.0)");
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  vi.restoreAllMocks();
});

// ── Every field of the catalogue ────────────────────────────────────────────

type Case = {
  with?: Partial<AppSettings>;
  /** What is entered: a switch is clicked, a list picked, a text typed, a path chosen. */
  enter?: string;
  expected: unknown;
};

const local: Partial<AppSettings> = { transcriptionMode: "localWhisper" };
const gemini: Partial<AppSettings> = { briefProvider: "gemini" };
const own: Partial<AppSettings> = {
  briefProvider: "openaiCompatible",
  briefBaseUrl: "http://127.0.0.1:11434/v1",
  briefOpenaiModel: "m",
};
const diarize: Partial<AppSettings> = {
  exportWebVtt: true,
  diarizePythonPath: "C:\\py.exe",
};

const CASES: Partial<Record<keyof AppSettings, Case>> = {
  transcriptionMode: { enter: "localWhisper", expected: "localWhisper" },
  apiBaseUrl: { enter: "https://example.test/v1", expected: "https://example.test/v1" },
  apiModel: { enter: "m-2", expected: "m-2" },
  apiKey: { enter: "new-key", expected: "new-key" },
  whisperCliPath: { with: local, enter: "C:\\w.exe", expected: "C:\\w.exe" },
  whisperModelsDir: { with: local, enter: "C:\\models", expected: "C:\\models" },
  whisperModel: { with: local, enter: "small", expected: "small" },
  whisperAcceleration: { with: local, enter: "cpu", expected: "cpu" },
  filenameTemplate: { enter: "{title}.{ext}", expected: "{title}.{ext}" },
  keepDownloadedVideo: { expected: true },
  keepDownloadedAudio: { expected: true },
  keepMediaInfo: { expected: true },
  downloadedAudioFormat: { with: { keepDownloadedAudio: true }, enter: "mp3", expected: "mp3" },
  recursiveFolderScan: { expected: true },
  keepSrt: { expected: true },
  exportWebVtt: { expected: true },
  ffmpegPath: { enter: "C:\\ffmpeg.exe", expected: "C:\\ffmpeg.exe" },
  ytDlpPath: { enter: "C:\\yt-dlp.exe", expected: "C:\\yt-dlp.exe" },
  ytDlpJsRuntimes: { enter: "deno", expected: "deno" },
  ytDlpIgnoreConfig: { expected: false },
  cookiesProfile: { with: { cookiesFromBrowser: "firefox" }, enter: "ab12.blog", expected: "ab12.blog" },
  useSubtitlesWhenAvailable: { expected: false },
  subtitlePriorityLangs: { enter: "de, en", expected: ["de", "en"] },
  downloadMinIntervalMs: { enter: "30", expected: 30000 },
  downloadJitterMs: { enter: "7", expected: 7000 },
  labelSpeakers: { with: local, expected: true },
  diarizeSpeakers: { with: diarize, expected: true },
  hfToken: { enter: "hf_new", expected: "hf_new" },
  diarizePythonPath: { enter: "C:\\venv\\python.exe", expected: "C:\\venv\\python.exe" },
  diarizeScriptPath: { enter: "C:\\run.py", expected: "C:\\run.py" },
  diarizeFailPolicy: {
    with: { ...diarize, diarizeSpeakers: true },
    enter: "failJob",
    expected: "failJob",
  },
  geminiApiKey: { with: gemini, enter: "new-google", expected: "new-google" },
  generateBrief: { with: gemini, expected: true },
  briefDocMode: { with: gemini, enter: "fdd", expected: "fdd" },
  briefModel: { with: gemini, enter: "g-1", expected: "g-1" },
  briefFailPolicy: { with: gemini, enter: "failJob", expected: "failJob" },
  briefModelProfile: {
    with: { ...gemini, briefDocMode: "fdd" },
    enter: "accurate",
    expected: "accurate",
  },
  briefModelAccurate: {
    with: { ...gemini, briefDocMode: "fdd", briefModelProfile: "accurate" },
    enter: "g-2",
    expected: "g-2",
  },
  briefCropParticipantPanel: { with: gemini, expected: false },
  briefBaseUrl: { with: own, enter: "https://example.test/v1", expected: "https://example.test/v1" },
  briefOpenaiModel: { with: own, enter: "qwen", expected: "qwen" },
  briefApiKey: { with: own, enter: "new-brief", expected: "new-brief" },
  briefPartChars: { with: own, enter: "4000", expected: 4000 },
};

const fields = Object.values(SETTINGS_CATALOG).filter(
  (e) => e.level === "advanced" && GROUPS.includes(e.group),
);

describe("every advanced field of the five groups", () => {
  it("has a case here", () => {
    expect(Object.keys(CASES).sort()).toEqual(fields.map((e) => e.key).sort());
  });

  it.each(fields.map((e) => [e.key, e] as const))(
    "%s is shown with its words and saved alone",
    async (key, entry) => {
      const { with: patch = {}, enter, expected } = CASES[key]!;
      await openAdvanced(patch);
      const before = structuredClone(file);

      if (key === "cookiesProfile") {
        // The sign-in block of card 81 holds the profile.
        const block = setting("cookiesFromBrowser");
        fireEvent.change(within(block).getAllByRole("combobox")[1], { target: { value: enter } });
      } else {
        const box = setting(key);
        expect(screen.getByTestId("settings-advanced")).toContainElement(box);
        expect(box).toHaveTextContent(catalog[key].label);
        expect(box).toHaveTextContent(catalog[key].hint);
        const control = box.querySelector<HTMLInputElement>("input, select")!;
        if (entry.control === "toggle") {
          expect(control.type).toBe("checkbox");
          fireEvent.click(control);
        } else {
          if (entry.control === "secret") expect(control.type).toBe("password");
          if (entry.control === "number") expect(control.type).toBe("number");
          if (entry.control === "select") expect(control.tagName).toBe("SELECT");
          if (entry.control === "path") {
            expect(within(box).getByRole("button", { name: /Choose/ })).toBeInTheDocument();
          }
          fireEvent.change(control, { target: { value: enter } });
          if (control.tagName !== "SELECT") fireEvent.blur(control);
        }
      }
      await settle();

      expect(saved).toHaveLength(1);
      expect(saved[0]).toEqual({ ...before, [key]: expected });
    },
  );
});

describe("settings of 2.x with a profile", () => {
  it.each(["quality", "power"] as const)(
    "opening and leaving every field changes nothing (%s)",
    async (profileId) => {
      await openAdvanced({
        profileId,
        exportWebVtt: true,
        labelSpeakers: true,
        diarizeSpeakers: true,
        generateBrief: true,
        keepDownloadedVideo: true,
        whisperModel: "large-v3",
        transcriptionMode: "browserWhisper",
        downloadMinIntervalMs: 500,
        briefModelProfile: "accurate",
        subtitlePriorityLangs: ["uk"],
      });
      const before = structuredClone(file);
      const typed = screen
        .getByTestId("settings-screen")
        .querySelectorAll<HTMLInputElement>("input:not([type=checkbox]), textarea");
      for (const input of typed) {
        fireEvent.focus(input);
        fireEvent.blur(input);
      }
      await settle();
      expect(saved).toHaveLength(0);
      // The profile is not offered as a choice.
      expect(document.querySelector('[data-setting="profileId"]')).toBeNull();

      await click(within(setting("recursiveFolderScan")).getByRole("checkbox"));
      expect(saved).toEqual([{ ...before, recursiveFolderScan: true }]);
    },
  );
});

describe("why a switch cannot work is said next to it", () => {
  const cases: Array<[string, Partial<AppSettings>, string, string]> = [
    ["no recognition key", { apiKey: "" }, "transcriptionMode", "recognitionNeedsKey"],
    ["WebVTT off", { ...local, language: "en" }, "labelSpeakers", "webvttOff"],
    [
      "not English",
      { ...local, exportWebVtt: true, language: "ru" },
      "labelSpeakers",
      "languageNotEnglish",
    ],
    [
      "speakers are separated instead",
      { ...local, ...diarize, diarizeSpeakers: true },
      "labelSpeakers",
      "diarizeReplacesSpeakerLabels",
    ],
    ["no token", { ...diarize, hfToken: "" }, "diarizeSpeakers", "diarizeNeedsToken"],
    ["no Python", { exportWebVtt: true }, "diarizeSpeakers", "diarizeNeedsPython"],
    [
      "summary needs sound",
      { ...gemini, generateBrief: true },
      "useSubtitlesWhenAvailable",
      "briefNeedsAudio",
    ],
    ["no Google key", { ...gemini, geminiApiKey: "" }, "generateBrief", "summaryNeedsKey"],
    [
      "no address of the service",
      { briefProvider: "openaiCompatible" },
      "generateBrief",
      "summaryNeedsAddress",
    ],
    [
      "accurate is for FDD",
      { ...gemini, briefModelProfile: "accurate" },
      "briefDocMode",
      "accurateOnlyForFdd",
    ],
  ];

  it.each(cases)("%s", async (_name, patch, key, reason) => {
    await openAdvanced(patch);
    expect(words.reason[reason]).toBeTruthy();
    expect(setting(key)).toHaveTextContent(words.reason[reason]);
    const control = setting(key).querySelector("input, select")!;
    expect(control).toHaveAccessibleDescription(expect.stringContaining(words.reason[reason]));
  });

  it("says nothing when the switch can work", async () => {
    await openAdvanced({ ...local, ...diarize, language: "en" });
    for (const key of ["transcriptionMode", "diarizeSpeakers", "useSubtitlesWhenAvailable"]) {
      for (const reason of Object.values(words.reason)) {
        expect(setting(key)).not.toHaveTextContent(reason);
      }
    }
  });

  it("does not call a key missing when it could only not be read", async () => {
    await openAdvanced({ apiKey: "", unreadSecrets: ["apiKey"] });
    expect(setting("transcriptionMode")).not.toHaveTextContent(words.reason.recognitionNeedsKey);
  });
});

describe("what is paid or leaves the computer", () => {
  it("is said next to online recognition and summaries", async () => {
    await openAdvanced(gemini);
    expect(setting("transcriptionMode")).toHaveTextContent(words.paid.recognition);
    expect(setting("generateBrief")).toHaveTextContent(words.paid.summary);
    expect(words.paid.recognition + words.paid.summary).not.toMatch(/[$€₴]|\d/);
  });

  it("is not said for services on this computer", async () => {
    await openAdvanced({ ...own, apiBaseUrl: "http://localhost:9000/v1" });
    expect(setting("transcriptionMode")).not.toHaveTextContent(words.paid.recognition);
    expect(setting("generateBrief")).not.toHaveTextContent(words.paid.summary);
    expect(setting("briefBaseUrl")).toHaveTextContent(en.brief.address_local);
  });

  it("warns about a key sent without encryption", async () => {
    await openAdvanced({ ...own, briefBaseUrl: "http://example.test/v1" });
    expect(setting("briefBaseUrl")).toHaveTextContent(en.brief.address_external);
    expect(setting("briefBaseUrl")).toHaveTextContent(en.brief.key_plain_http);
  });
});

describe("the groups", () => {
  const groupOf = (title: string) =>
    within(screen.getByTestId("settings-advanced"))
      .getByRole("heading", { name: title })
      .closest("details")!;

  it("fold, with the most needed on top and open", async () => {
    await openAdvanced(gemini);
    const titles = [...screen.getByTestId("settings-advanced").querySelectorAll("summary h3")].map(
      (h) => h.textContent,
    );
    const group = en.screen.group;
    expect(titles).toEqual([
      group.recognition,
      group.result,
      group.summary,
      group.download,
      group.speakers,
      group.images,
      group.developer,
    ]);
    expect(groupOf(group.recognition)).toHaveAttribute("open");
    expect(groupOf(group.speakers)).not.toHaveAttribute("open");
  });

  it("opens the group of a field that was asked for", async () => {
    mockBackend({ apiKey: "" });
    render(<App />);
    await settle();
    await click(within(screen.getAllByTestId("not-ready")[0]).getByRole("button"));
    expect(setting("apiKey").closest("details")).toHaveAttribute("open");
  });

  it("keeps the way of recognition inside the app, with the models it can hold", async () => {
    await openAdvanced({ transcriptionMode: "browserWhisper", whisperModel: "large-v3" });
    expect(within(setting("transcriptionMode")).getByRole("combobox")).toHaveValue("browserWhisper");
    expect(setting("transcriptionMode")).toHaveTextContent(en.transcription.browser_warn);
    const model = within(setting("whisperModel")).getByRole("combobox") as HTMLSelectElement;
    expect([...model.options].map((o) => o.value)).not.toContain("large-v3");
    expect(model).toHaveValue("medium");
    expect(setting("whisperModel")).toHaveTextContent("large-v3 / turbo are too heavy");
    expect(saved).toHaveLength(0);
  });
});

describe("the words", () => {
  it("of reasons and prices are there in en, ru and uk", () => {
    for (const part of ["reason", "paid"] as const) {
      const keys = Object.keys(words[part] ?? {}).sort();
      expect(keys.length).toBeGreaterThan(0);
      for (const other of [ru, uk]) {
        expect(
          Object.keys((other.screen as unknown as Record<string, Words>)[part] ?? {}).sort(),
        ).toEqual(keys);
      }
    }
  });
});
