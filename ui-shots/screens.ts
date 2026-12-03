/** Every screen the harness can photograph: the data the backend gives it and the clicks that open it. */
import type { Page } from "@playwright/test";
import type { QueueItem } from "../src/types/queue";
import { defaultAppSettings, type AppSettings, type DependencyReport } from "../src/types/settings";
import type { MockState } from "./tauriMock";

export type Screen = {
  state: (settings: AppSettings) => MockState;
  /** Brings the loaded page to the state to be photographed. */
  open?: (page: Page) => Promise<void>;
};

const readyDeps: DependencyReport = {
  ffmpegFound: true,
  ffmpegPath: "C:\\Tools\\ffmpeg.exe",
  ytDlpFound: true,
  ytDlpPath: "C:\\Tools\\yt-dlp.exe",
  whisperCliFound: true,
  whisperCliPath: "C:\\Tools\\whisper-cli.exe",
  whisperModelReady: true,
};

/** Made-up settings of a finished setup. */
export function baseSettings(over: Partial<AppSettings> = {}): AppSettings {
  return {
    ...defaultAppSettings,
    outputDir: "C:\\Users\\demo\\Documents\\v2t",
    transcriptionMode: "localWhisper",
    onboardingCompleted: true,
    ...over,
  };
}

function backend(settings: AppSettings, extra: MockState["replies"] = {}): MockState {
  return {
    replies: {
      load_settings: settings,
      check_dependencies: readyDeps,
      default_documents_dir: "C:\\Users\\demo\\Documents",
      default_whisper_models_dir: "C:\\Users\\demo\\models",
      "plugin:app|version": "3.0.0",
      get_api_server_info: { enabled: false, running: false, port: 8788, bearerToken: "", baseUrl: "http://127.0.0.1:8788" },
      load_ui_queue_state: { items: [], disk: {} },
      ui_queue_unread_rows: 0,
      list_whisper_models: [{ id: "large-v3-turbo", fileName: "ggml-large-v3-turbo.bin", sizeMib: 1550 }],
      detect_gpu: null,
      ...extra,
    },
  };
}

/** Made-up records in every state a row can be in. */
const queue: QueueItem[] = [
  {
    id: "waiting",
    kind: "url",
    source: "https://youtube.com/watch?v=demo1",
    displayLabel: "How I film a week of reels in one evening",
    language: null,
    acquire: { status: "pending", attempts: 0 },
    transcribe: { status: "pending", attempts: 0 },
  },
  {
    id: "failed",
    kind: "url",
    source: "https://youtu.be/demo2",
    displayLabel: "youtu.be/demo2",
    language: "uk",
    acquire: { status: "error", attempts: 2, detail: "HTTP 403", failureKind: "forbidden" },
    transcribe: { status: "pending", attempts: 0 },
  },
  {
    id: "done",
    kind: "file",
    source: "D:\\Video\\recipe.mp4",
    displayLabel: "Сирники без борошна — рецепт на швидку руку",
    language: "ru",
    acquire: { status: "done", attempts: 1 },
    transcribe: { status: "done", attempts: 1 },
    transcriptPath: "C:\\Users\\demo\\Documents\\v2t\\recipe.txt",
  },
];

export const screens: Record<string, Screen> = {
  home: { state: (s) => backend(s) },
  queue: {
    state: (s) => backend(s, { load_ui_queue_state: { items: queue, disk: {} } }),
    open: async (page) => {
      await page.getByTestId("queue-row").first().waitFor();
      await page.locator(".log-toggle").click();
    },
  },
  setup: {
    state: (s) =>
      backend(s, {
        check_dependencies: { ...readyDeps, ytDlpFound: false, whisperCliFound: false, whisperModelReady: false },
      }),
    open: async (page) => {
      await page.locator(".setup-notice-details summary").click();
    },
  },
  prefs: {
    state: (s) => backend(s),
    open: async (page) => {
      await page.getByTestId("open-preferences-header").click();
      await page.getByTestId("settings-theme").scrollIntoViewIfNeeded();
    },
  },
  "prefs-engine": {
    state: (s) => backend(s),
    open: async (page) => {
      await page.getByTestId("open-preferences-header").click();
      await page.getByTestId("prefs-depth-engine").click();
    },
  },
  help: {
    state: (s) => backend(s),
    open: async (page) => {
      await page.getByTestId("open-help").click();
    },
  },
  wizard: {
    state: (s) => backend({ ...s, onboardingCompleted: false }),
    open: async (page) => {
      await page.getByRole("dialog").waitFor();
    },
  },
};
