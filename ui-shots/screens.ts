/** Every screen the harness can photograph: the data the backend gives it and the clicks that open it. */
import type { Page } from "@playwright/test";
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

export const screens: Record<string, Screen> = {
  home: { state: (s) => backend(s) },
};
