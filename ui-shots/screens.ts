/** Every screen the harness can photograph: the data the backend gives it and the clicks that open it. */
import type { Page } from "@playwright/test";
import type { QueueItem } from "../src/types/queue";
import { defaultAppSettings, type AppSettings, type DependencyReport } from "../src/types/settings";
import type { MockState } from "./tauriMock";

export type Screen = {
  state: (settings: AppSettings) => MockState;
  /** Brings the loaded page to the state to be photographed. */
  open?: (page: Page) => Promise<void>;
  /** Run before the page loads, for a state in which the settings are not read. */
  before?: (page: Page, settings: AppSettings) => Promise<void>;
  /** Only these skins; the whole matrix when absent. */
  skins?: ReadonlyArray<"paper" | "studio">;
  /** Only these sizes; the matrix sizes when absent. */
  sizes?: ReadonlyArray<{ width: number; height: number }>;
  /** Only these languages; the matrix languages when absent. */
  languages?: ReadonlyArray<"en" | "ru" | "uk">;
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

/** Made-up statuses of components and models (card 115). */
const MB = 1024 * 1024;
const component = (name: string, version: string, size: number, over: Record<string, unknown> = {}) => ({
  name,
  installed: version,
  previous: null,
  available: version,
  updateAvailable: false,
  compatible: true,
  busy: false,
  source: "downloaded",
  activeVersion: version,
  error: null,
  sizeBytes: size * MB,
  diskBytes: size * 2 * MB,
  path: `C:\\Users\\demo\\AppData\\Roaming\\v2t\\components\\${name}\\${version}\\${name}.exe`,
  sourceHost: "github.com",
  ...over,
});
const absent = {
  installed: null,
  source: null,
  activeVersion: null,
  updateAvailable: true,
  diskBytes: 0,
  path: null,
};
const tools = (over: Record<string, unknown> = {}) => [
  component("yt-dlp", "2026.12.06", 23, over),
  component("deno", "2.9.8", 41, over),
  component("ffmpeg", "n9.1-7", 171, over),
];
const model = (id: string, purpose: string, size: number, memory: number, over: Record<string, unknown> = {}) => ({
  id,
  fileName: `ggml-${id}.bin`,
  state: "missing",
  bytesOnDisk: 0,
  sizeBytes: size * MB,
  sizeMib: size,
  minMemoryMb: memory,
  purposeKey: `settings.models.purpose.${purpose}`,
  downloadable: true,
  isDefault: id === "large-v3-turbo",
  legacy2x: false,
  sourceHost: "huggingface.co",
  ...over,
});
const installed = (size: number) => ({
  state: "ready",
  bytesOnDisk: size * MB,
  path: "C:\\Users\\demo\\models\\ggml-model.bin",
});
const models = (turbo: Record<string, unknown> = installed(1550), vad: Record<string, unknown> = installed(1)) => [
  model("large-v3-turbo", "fast_accurate", 1550, 2600, turbo),
  model("large-v3-turbo-q8_0", "balanced_light", 834, 2200),
  model("large-v3-turbo-q5_0", "saving", 548, 1500),
  model("small", "light", 465, 1000),
  model("silero-vad", "vad", 1, 100, vad),
];

function backend(settings: AppSettings, extra: MockState["replies"] = {}): MockState {
  return {
    replies: {
      components_statuses: tools(),
      models_statuses: models(),
      models_language_hint:
        settings.uiLanguage === "uk" ? "settings.models.warn.uk_set_language" : null,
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

/** Six records, one in every state a stored row can be in (card 95). */
const stored = (
  id: string,
  displayLabel: string,
  acquire: QueueItem["acquire"],
  transcribe: QueueItem["transcribe"],
  extra: Partial<QueueItem> = {},
): QueueItem => ({
  id,
  kind: "url",
  source: `https://youtube.com/watch?v=${id}`,
  displayLabel,
  language: null,
  createdAt: Date.UTC(2026, 11, 2),
  acquire,
  transcribe,
  ...extra,
});
const stage = (status: QueueItem["acquire"]["status"], detail?: string) => ({
  status,
  attempts: 1,
  detail,
});

const six: QueueItem[] = [
  ...queue.map((it) => ({ ...it, createdAt: Date.UTC(2026, 11, 2) })),
  stored(
    "stopped",
    "Release call: what ships on the sixteenth, who checks the installer and what waits",
    stage("cancelled", "Cancelled"),
    stage("pending"),
  ),
  stored("reused", "Team sync", stage("done"), stage("done"), {
    reused: true,
    transcriptPath: "C:\\Users\\demo\\Documents\\v2t\\team-sync.txt",
  }),
  stored("unsupported", "tiktok.com/@demo/photo/1", stage("unsupported"), stage("cancelled")),
];

const withRecords = (s: AppSettings) =>
  backend(s, { load_ui_queue_state: { items: six, disk: {} } });

/** Card 208: six records of different states and days, for the feed: working, today, yesterday, earlier. */
const feedSix = (): QueueItem[] => {
  const day = 86_400_000;
  const noon = (back: number) => {
    const d = new Date();
    d.setDate(d.getDate() - back);
    d.setHours(12, 0, 0, 0);
    return d.getTime();
  };
  const path = (name: string) => `C:\\Users\\demo\\Documents\\v2t\\${name}.txt`;
  return [
    stored("f-work", "Как я снимаю неделю роликов за вечер", { status: "waiting", attempts: 1, nextAttemptAt: Date.now() + day }, stage("pending"), {
      createdAt: Date.now(),
    }),
    stored("f-today", "Release call: what ships on the sixteenth", stage("done"), stage("done"), {
      createdAt: Date.now() - 60_000,
      scenario: "summary",
      transcriptPath: path("release"),
    }),
    stored("f-file", "Созвон с командой про выпуск.mp4", stage("done"), stage("done"), {
      kind: "file",
      source: "D:\\Video\\Созвон с командой про выпуск.mp4",
      createdAt: noon(1),
      transcriptPath: path("call"),
    }),
    stored("f-error", "Распаковка новой камеры", stage("error", "HTTP Error 404"), stage("pending"), { createdAt: noon(1) }),
    stored("f-stopped", "Questions from subscribers", stage("cancelled", "Cancelled"), stage("pending"), { createdAt: noon(5) }),
    stored("f-old", "Як я монтую ролик за годину", stage("done"), stage("done"), {
      createdAt: noon(9),
      transcriptPath: path("edit"),
    }),
  ];
};
const withFeed = (s: AppSettings) => backend(s, { load_ui_queue_state: { items: feedSix(), disk: {} } });
const feedReady = async (page: Page) => {
  await page.getByTestId("queue-row").first().waitFor({ state: "attached" });
  await showFeed(page);
};

/** In a narrow window the feed is a sheet behind the "Records" button. */
async function showFeed(page: Page) {
  const opener = page.getByTestId("open-records");
  if (await opener.isVisible()) await opener.click();
}

const record = (id: string): Screen => ({
  state: withRecords,
  open: async (page) => {
    await page.getByTestId("queue-row").first().waitFor({ state: "attached" });
    await showFeed(page);
    await page.locator(`[data-record="${id}"]`).click();
  },
});

const picked = [
  "D:\\Video\\Созвон с командой про выпуск.mp4",
  "D:\\Video\\-interview with a very long file name about the whole release.mp3",
  "D:\\Video\\recipe.m4a",
];

/** The add screen after something was chosen (card 96). */
const emitDrag = (page: Page, event: string) =>
  page.evaluate((name) => {
    const emit = (window as unknown as { __emit: (e: string, p: unknown) => void }).__emit;
    emit(name, { paths: ["D:\\a\\one.mp4"], position: { x: 1, y: 1 } });
  }, event);

/** A place of the left column; in a narrow window it is inside the sheet. */
async function openPlace(page: Page, testId: string) {
  await showFeed(page);
  await page.getByTestId(testId).click();
}
const openSettings = (page: Page) => openPlace(page, "open-preferences-header");

/** One folding block of the advanced level (card 103), opened and at the top. */
const settingsGroup = (field: string, over: Partial<AppSettings> = {}): Screen => ({
  state: (s) => backend({ ...s, ...over }),
  open: async (page) => {
    await openSettings(page);
    await page.getByTestId("settings-advanced-toggle").click();
    const group = page
      .getByTestId("settings-advanced")
      .locator("section.settings-group", { has: page.locator(`[data-setting="${field}"]`) });
    // The block itself, not a "More" inside one of its fields.
    const folded = group.locator(":scope > details");
    if ((await folded.getAttribute("open")) === null) await folded.locator(":scope > summary").click();
    await group.evaluate((el) => el.scrollIntoView());
  },
});

/** The REST block with the server on, running or stopped by a taken port. */
const rest = (running: boolean): Screen => {
  const apiServer = {
    enabled: true,
    port: 8788,
    bearerToken: "made-up-token",
    webhookAllowedHosts: ["hooks.example.com"],
    allowedFolders: ["D:\\Recordings"],
  };
  const info = { ...apiServer, running, baseUrl: "http://127.0.0.1:8788" };
  const block = settingsGroup("apiServer", { apiServer });
  return {
    ...block,
    state: (s) => {
      const state = block.state(s);
      return {
        ...state,
        replies: { ...state.replies, get_api_server_info: info, api_server_apply: info },
        failures: running
          ? undefined
          : { api_server_apply: "bind 127.0.0.1:8788: os error 10048 (is the port already in use?)" },
      };
    },
  };
};

/** The settings screen (card 102). */
const settingsScreens: Record<string, Screen> = {
  "settings-group-recognition": settingsGroup("transcriptionMode", {
    transcriptionMode: "httpApi",
    apiKey: "",
  }),
  "settings-group-result": settingsGroup("exportWebVtt"),
  "settings-group-summary": settingsGroup("generateBrief", {
    briefProvider: "gemini",
    geminiApiKey: "",
  }),
  "settings-group-download": settingsGroup("useSubtitlesWhenAvailable", {
    generateBrief: true,
  }),
  "settings-group-images": settingsGroup("visionMode", { visionMode: "gemini", geminiApiKey: "" }),
  "settings-rest-off": settingsGroup("apiServer"),
  "settings-rest-on": rest(true),
  "settings-rest-port-taken": rest(false),
  "settings-log": {
    state: (s) => backend(s),
    open: async (page) => {
      await openSettings(page);
      await page.getByTestId("settings-advanced-toggle").click();
      await page.getByTestId("settings-log").evaluate((el) => el.scrollIntoView({ block: "center" }));
    },
  },
  /** Card 118: the folded "Licenses" section opened, one license text open. One look (paper). */
  "settings-licenses": {
    skins: ["paper"],
    state: (s) => backend(s),
    open: async (page) => {
      await openSettings(page);
      await page.getByTestId("settings-advanced-toggle").click();
      const section = page.getByTestId("settings-licenses");
      await section.locator(":scope > details > summary").click();
      await section.getByTestId("license-deno").locator("details > summary").click();
      await section.evaluate((el) => el.scrollIntoView({ block: "start" }));
    },
  },
  "settings-simple": {
    state: (s) => backend(s),
    open: async (page) => {
      await openSettings(page);
      await page.getByTestId("settings-simple").waitFor();
    },
  },
  "settings-advanced": {
    state: (s) => backend(s),
    open: async (page) => {
      await openSettings(page);
      await page.getByTestId("settings-advanced-toggle").click();
      await page.getByTestId("settings-advanced").evaluate((el) => el.scrollIntoView());
    },
  },
  "settings-save-failed": {
    state: (s) => ({
      ...backend(s),
      failures: { save_settings: "Failed to write settings: [diskFull] no space left on device" },
    }),
    open: async (page) => {
      await openSettings(page);
      const field = page.locator('[data-setting="copyWithTimestamps"]');
      await field.locator("input").click();
      await field.locator(".setting-state button").waitFor();
      await field.evaluate((el) => el.scrollIntoView({ block: "center" }));
    },
  },
  "settings-found": {
    state: (s) => backend({ ...s, transcriptionMode: "httpApi", apiKey: "" }),
    open: async (page) => {
      await page.getByTestId("not-ready").first().locator("button").click();
      await page.locator(".setting--found").waitFor();
    },
  },
};

/** The YouTube sign-in block (card 81) on the settings screen. */
const signIn = (
  browser: AppSettings["cookiesFromBrowser"],
  more: { found?: boolean; answer?: string } = {},
): Screen => ({
  state: (s) => {
    const state = backend(
      { ...s, cookiesFromBrowser: browser },
      {
        detect_browser_profiles:
          more.found === false
            ? { found: false, profiles: [] }
            : { found: true, profiles: [{ id: "ab12.blog", name: "blog" }] },
        check_youtube_signin: more.answer ?? null,
      },
    );
    return more.answer === "hang" ? { ...state, hangs: ["check_youtube_signin"] } : state;
  },
  open: async (page) => {
    await openSettings(page);
    const block = page.getByTestId("youtube-signin");
    if (browser !== "none") {
      await page.getByTestId("signin-found").filter({ hasText: /Firefox|Chrome/ }).waitFor();
    }
    if (!more.answer) {
      // Off: the top, with what is read. On: the browser, whether it is found, the button.
      if (browser === "none") await block.evaluate((el) => el.scrollIntoView({ block: "start" }));
      else await block.locator(".signin-actions").evaluate((el) => el.scrollIntoView({ block: "end" }));
      return;
    }
    await block.locator(".signin-actions button").click();
    // The end of the block: the button, what is going on and the answer.
    const end =
      more.answer === "hang" ? block.locator(".signin-actions") : page.getByTestId("signin-result");
    await end.evaluate((el) => el.scrollIntoView({ block: "end" }));
  },
});

/** The section of components (card 115), brought to the top or to one of its rows. */
const componentsScreen = (
  replies: MockState["replies"] = {},
  more: Partial<MockState> = {},
  after?: (page: Page) => Promise<void>,
): Screen => ({
  // The model a new installation has.
  state: (s) => ({ ...backend({ ...s, whisperModel: "large-v3-turbo" }, replies), ...more }),
  open: async (page) => {
    await openSettings(page);
    await page.getByTestId("settings-advanced-toggle").click();
    await page.getByTestId("component-silero-vad").waitFor();
    await page.getByTestId("settings-components").evaluate((el) => el.scrollIntoView());
    await after?.(page);
  },
});

/** The first button of a row: its one way on. */
const pressIn = (id: string) => async (page: Page) => {
  const row = page.getByTestId(`component-${id}`);
  await row.locator(".component-actions button").first().click();
  await row.evaluate((el) => el.scrollIntoView({ block: "center" }));
};

const lite = {
  check_dependencies: {
    ...readyDeps,
    ffmpegFound: false,
    ytDlpFound: false,
    whisperCliFound: false,
    whisperModelReady: false,
  },
  components_statuses: tools(absent),
  models_statuses: models({}, {}),
};

const componentScreens: Record<string, Screen> = {
  "components-ready": componentsScreen(),
  "components-lite": componentsScreen(lite),
  // Card 205: what is lacking is a line in the foot of the new record and a mark on Components.
  "setup-need": { state: (s) => backend({ ...s, whisperModel: "large-v3-turbo" }, lite) },
  // Where the button beside the reason on the main screen lands.
  "components-arrival": {
    state: (s) => backend({ ...s, whisperModel: "large-v3-turbo" }, lite),
    open: async (page) => {
      await page.getByTestId("not-ready").first().locator("button").click();
      await page.getByTestId("component-silero-vad").waitFor();
      await page.locator(".components-needed").waitFor();
    },
  },
  "components-downloading": componentsScreen(
    { ...lite, models_statuses: models({ state: "partial", bytesOnDisk: 620 * MB }, {}) },
    { hangs: ["models_install"] },
    pressIn("large-v3-turbo"),
  ),
  "components-update": componentsScreen({
    components_statuses: tools({ updateAvailable: true, available: "2027.01.10", previous: "2026.10.01" }),
  }),
  "components-error": componentsScreen(
    { components_statuses: tools({ updateAvailable: true, available: "2027.01.10" }) },
    { failures: { components_update: { code: "no_space", message: "", neededMb: 540, freeMb: 12, place: "C:" } } },
    pressIn("ffmpeg"),
  ),
  "components-models": componentsScreen({}, {}, async (page) => {
    await page.getByTestId("component-large-v3-turbo").evaluate((el) => el.scrollIntoView({ block: "center" }));
  }),
};

/** One made-up record, opened (card 97). */
const only = (row: QueueItem, more: Partial<MockState> = {}, after?: Screen["open"]): Screen => ({
  state: (s) => {
    const disk = { artifact: row.artifact ? "present" : "none", browser: "none", briefVideoOutsideWorkDir: false };
    return {
      ...backend(s, { load_ui_queue_state: { items: [row], disk: { [row.id]: disk } } }),
      ...more,
    };
  },
  open: async (page) => {
    await page.getByTestId("queue-row").first().waitFor({ state: "attached" });
    await showFeed(page);
    await page.locator(`[data-record="${row.id}"]`).click();
    await after?.(page);
  },
});

/** Start the run, then say what the backend would say about it. */
const working = (row: QueueItem, command: string, progress: Record<string, unknown>): Screen => {
  const screen = only(row, {}, async (page) => {
    await page.getByTestId("start-queue").click();
    await page.getByTestId("queue-progress-row").waitFor();
    await page.evaluate(
      (payload) => {
        const emit = (window as unknown as { __emit: (e: string, p: unknown) => void }).__emit;
        emit("queue-job-progress", payload);
      },
      { jobId: row.id, message: "", ...progress },
    );
  });
  return { ...screen, state: (s) => ({ ...screen.state(s), hangs: [command] }) };
};

const artifact = { workDir: "C:\\Temp\\v2t-demo", bytesOnDisk: 4 } as unknown as QueueItem["artifact"];
const videos = (statuses: Array<[string, string?]>): QueueItem["subtasks"] =>
  statuses.map(([status, reason], i) => ({
    id: `v${i + 1}`,
    index: i + 1,
    title: i === 1 ? "Ролик с очень длинным названием о том, как мы собирали выпуск" : `Reel ${i + 1}`,
    originalUrl: `https://youtu.be/v${i + 1}`,
    status: status as "done",
    reason,
  }));
const link = (extra: Partial<QueueItem> = {}, acquire = "pending", transcribe = "pending") =>
  stored("job", "Как я снимаю неделю роликов за вечер", stage(acquire as "done"), stage(transcribe as "done"), extra);

/** A batch that partly worked: ready, failed and stopped records side by side. */
const batch: QueueItem[] = [
  stored("batch-done", "Reel about the morning light", stage("done"), stage("done"), {
    transcriptPath: "C:\\Users\\demo\\Documents\\v2t\\light.txt",
  }),
  stored("batch-error", "Распаковка новой камеры", stage("error", "HTTP Error 404"), stage("pending")),
  stored("batch-done-2", "Як я монтую ролик за годину", stage("done"), stage("done"), {
    transcriptPath: "C:\\Users\\demo\\Documents\\v2t\\edit.txt",
  }),
  stored("batch-stopped", "Questions from subscribers", stage("cancelled", "Cancelled"), stage("pending")),
];

const processingScreens: Record<string, Screen> = {
  "proc-batch": {
    state: (s) => backend(s, { load_ui_queue_state: { items: batch, disk: {} } }),
    open: async (page) => {
      await page.getByTestId("queue-row").first().waitFor({ state: "attached" });
      await showFeed(page);
      await page.waitForTimeout(400);
    },
  },
  "proc-download": working(link(), "acquire_media_item", { phase: "yt-dlp", subtaskPercent: 40 }),
  "proc-parts": working(link({ artifact }, "done"), "transcribe_artifact", {
    phase: "transcribe",
    message: "Transcribing track 2/3 (splitting if file is large)…",
  }),
  "proc-playlist": working(
    link(
      {
        artifact,
        playlistTitle: "Reels of the week",
        subtasks: videos([["done"], ["running"], ["pending"], ["skipped", "already done"]]),
      },
      "done",
    ),
    "transcribe_artifact",
    { phase: "whisper", message: "Local Whisper: 55%" },
  ),
  "proc-stopped": only(
    link(
      // The same playlist of four as while it was worked on.
      {
        artifact,
        playlistTitle: "Reels of the week",
        subtasks: videos([["done"], ["pending"], ["error", "HTTP Error 404"], ["skipped", "already done"]]),
      },
      "done",
      "cancelled",
    ),
  ),
  "proc-partial": only(
    link(
      {
        transcriptPath: "C:\\Users\\demo\\Documents\\v2t\\reels.txt",
        scenario: "summary",
        summaryIssue: "summaryFailed",
        reasons: [{ field: "exportWebVtt", reasonCode: "browserWhisper" }],
      },
      "done",
      "done",
    ),
  ),
  "proc-refused": only(
    link({ acquire: { status: "error", attempts: 1, detail: "HTTP Error 429: Too Many Requests" } }),
  ),
};

/** The finished record (card 98). */
const shortText = [
  "Всем привет! Сегодня покажу, как я снимаю неделю роликов за один вечер и не выгораю.",
  "",
  "Сначала пишу список тем: семь строк, по одной на день. Свет ставлю у окна и больше не двигаю.",
  "Потом снимаю подряд и меняю только кофту.",
].join("\n");
const longText = Array.from(
  { length: 900 },
  (_, i) =>
    `${i + 1}. Це довге речення з тригодинного запису, сказане спокійним голосом без поспіху.`,
).join("\n");

const finished = (
  text: string | null,
  extra: Partial<QueueItem> = {},
  after?: Screen["open"],
): Screen => {
  const row = link(
    { transcriptPath: "C:\\Users\\demo\\Documents\\v2t\\reels.txt", madeBy: "local", ...extra },
    "done",
    "done",
  );
  return only(
    row,
    text === null
      ? { failures: { read_record_text: "transcript-missing: gone" } }
      : {},
    async (page) => {
      await page.getByTestId(text === null ? "text-problem" : "result-text").waitFor();
      await after?.(page);
    },
  );
};
/** `only` replaces the replies when given them, so the text is added on top. */
const withText = (screen: Screen, text: string): Screen => ({
  ...screen,
  state: (s) => {
    const state = screen.state({ ...s, geminiApiKey: "made-up" });
    return { ...state, replies: { ...state.replies, read_record_text: text } };
  },
});

/** The same screen with the speech sent to an online service. */
const cloud = (screen: Screen): Screen => ({
  ...screen,
  state: (s) => screen.state({ ...s, transcriptionMode: "httpApi", apiKey: "made-up" }),
});

/** A stored record with a video and its key frames (card 166): the frames stand at their paragraphs. */
const SECOND = 1000;
const framePicture = (n: number, color: string) =>
  `data:image/svg+xml;utf8,${encodeURIComponent(
    `<svg xmlns="http://www.w3.org/2000/svg" width="320" height="180"><rect width="320" height="180" fill="${color}"/><text x="24" y="112" font-size="64" fill="white">${n}</text></svg>`,
  )}`;
const framesLines = [
  "Начинаем созвон по выпуску, всем добрый день.",
  "Сначала посмотрим слайды с планом на неделю.",
  "Дальше показываю макет нового экрана записи.",
  "Потом разбираем замечания по установщику.",
  "В конце договариваемся, кто и что проверяет до четверга.",
];
const framesDoc = {
  id: "rec-frames",
  title: "Созвон по выпуску",
  madeBy: "local",
  hasTimes: true,
  durationMs: 150 * SECOND,
  sourceKind: "local",
  speakers: [],
  phrases: framesLines.map((text, i) => ({
    id: i + 1,
    kind: "speech",
    startMs: i * 30 * SECOND,
    endMs: i * 30 * SECOND + 8 * SECOND,
    text,
    speakerId: null,
  })),
  paragraphs: framesLines.map((_, i) => ({
    phraseIds: [i + 1],
    speakerId: null,
    startMs: i * 30 * SECOND,
    endMs: i * 30 * SECOND + 8 * SECOND,
  })),
};
const framesScreen = (): Screen => {
  const base = finished(framesLines.join("\n"), {}, async (page) => {
    // The frames stand under the text, below the first screen.
    await page.locator(".rt-frames img").first().waitFor();
    await page.locator(".rt-frames").nth(1).scrollIntoViewIfNeeded();
  });
  return {
    ...base,
    state: (s) => {
      const state = base.state(s);
      return {
        ...state,
        replies: {
          ...state.replies,
          read_record_text: framesLines.join("\n"),
          open_record_for_item: "rec-frames",
          read_record: framesDoc,
          open_record_media: {
            path: "D:\\Video\\release-call.mp4",
            kind: "video",
            from: "original",
          },
          // The stand has no ffmpeg: the frames are the ones a finished run would have left.
          record_key_frames: {
            hasVideo: true,
            frames: [
              [12, "#2d6a4f"],
              [41, "#1d4e89"],
              [44, "#6a4c93"],
              [75, "#a4452c"],
              [118, "#3d405b"],
            ].map(([at, color]) => ({
              ms: Number(at) * SECOND,
              path: framePicture(Number(at), String(color)),
            })),
          },
        },
      };
    },
  };
};

/** Card 210: the panel of a stored text with times: one row, and each of its lists open. */
/** `list`: the id of the list to open, found by what its button controls (any language). */
const panelScreen = (list?: string): Screen => {
  const base = finished(framesLines.join("\n"), {}, async (page) => {
    await page.getByTestId("result-bar").waitFor();
    if (list) await page.locator(`[aria-controls="${list}"]`).click();
  });
  return {
    ...base,
    state: (s) => {
      const state = base.state(s);
      return {
        ...state,
        replies: {
          ...state.replies,
          read_record_text: framesLines.join("\n"),
          open_record_for_item: "rec-frames",
          read_record: framesDoc,
          record_clipboard_text: framesLines.join("\n"),
          open_record_media: null,
          record_key_frames: { hasVideo: false, frames: [] },
        },
      };
    },
  };
};

const resultScreens: Record<string, Screen> = {
  "result-short": withText(finished(shortText), shortText),
  "result-long": withText(finished(longText, { madeBy: "cloud" }), longText),
  "result-cloud": cloud(
    withText(finished(shortText, { madeBy: "cloud", madeByHost: "api.openai.com" }), shortText),
  ),
  "result-long-end": withText(
    finished(longText, {}, async (page) => {
      const more = page.locator(".result-more");
      while (await more.count()) await more.click();
      await page.locator(".result-end").evaluate((el) => el.scrollIntoView({ block: "center" }));
    }),
    longText,
  ),
  "result-language": withText(finished(longText, { language: "ru" }), longText),
  "result-copied": withText(
    finished(shortText, {}, async (page) => {
      await page.evaluate(() => {
        Object.defineProperty(navigator, "clipboard", {
          value: { writeText: async () => {} },
        });
      });
      await page.locator(".result-copy").click();
      await page.getByTestId("copy-status").filter({ hasText: /./ }).waitFor();
    }),
    shortText,
  ),
  "result-subtitles": withText(
    finished(shortText, {
      madeBy: undefined,
      transcribe: { status: "done", attempts: 1, detail: "Saved (subs ru): reels.txt" },
    }),
    shortText,
  ),
  "result-missing": finished(null),
  "record-frames": framesScreen(),
  "result-panel": panelScreen(),
  "result-panel-copy": panelScreen("result-copy-list"),
  "result-panel-save": panelScreen("result-export-list"),
  "result-panel-more": panelScreen("rt-more-list"),
};

/** The summary of a finished record (card 99); a made-up call. */
const call = [
  "Всем привет, начинаем созвон по выпуску.",
  "",
  "Решили: выпускаем в пятницу, установщик проверяем до четверга.",
  "",
  "Анна проверит установщик на чистой машине и напишет, что не так.",
].join("\n");
const callTimed = [
  "WEBVTT",
  "",
  "00:00:05.000 --> 00:00:09.000",
  "Всем привет, начинаем созвон по выпуску.",
  "",
  "00:12:30.000 --> 00:12:40.000",
  "Решили: выпускаем в пятницу, установщик проверяем до четверга.",
  "",
  "00:20:00.000 --> 00:20:09.000",
  "Анна проверит установщик на чистой машине и напишет, что не так.",
].join("\n");
const callSummary = (incomplete: Record<string, unknown> = {}) => ({
  summary: "Команда договорилась о дате выпуска и о том, кто проверяет установщик.",
  purpose: "",
  decisions: [{ text: "Выпускаем в пятницу", time: "00:12:34" }],
  tasks: [
    {
      description: "Проверить установщик на чистой машине",
      assignee: "Анна",
      deadline: "до четверга",
      time: "00:20:05",
    },
    { description: "Написать заметки о выпуске", assignee: null, deadline: null, time: null },
  ],
  openQuestions: [{ text: "Кто сообщит пользователям?", time: null }],
  madeBy: { provider: "gemini", model: "gemini-3.1-flash-lite", host: "generativelanguage.googleapis.com" },
  incomplete: { withoutFrames: false, transcriptGaps: false, missingParts: [], ...incomplete },
});

type SummaryShot = {
  row?: Partial<QueueItem>;
  /** Null: nothing is saved for this record. */
  saved?: Record<string, unknown> | null;
  key?: string;
  after?: Screen["open"];
  hangs?: string[];
};

const summaryScreen = ({ row = {}, saved = callSummary(), key = "made-up", after, hangs }: SummaryShot): Screen => {
  const item = link(
    {
      transcriptPath: "C:\\Users\\demo\\Documents\\v2t\\release-call.txt",
      scenario: "summary",
      madeBy: "local",
      ...row,
    },
    "done",
    "done",
  );
  const screen = only(item, {}, async (page) => {
    await page.locator(".summary-fold").waitFor();
    await after?.(page);
  });
  const folder = "C:\\Users\\demo\\Documents\\v2t\\";
  return {
    ...screen,
    state: (s) => {
      const state = screen.state({ ...s, geminiApiKey: key });
      return {
        ...state,
        hangs,
        replies: {
          ...state.replies,
          read_record_text: call,
          pending_sends: [],
          find_brief_result: saved && {
            data: `${folder}release-call.brief.json`,
            pdf: `${folder}release-call.brief.pdf`,
            markdown: `${folder}release-call.brief.md`,
            timed: callTimed,
          },
          read_brief_result: saved,
          brief_result_clipboard: "Release call",
        },
      };
    },
  };
};

/** Card 214: the stored record of the call under its summary, with the speakers told apart or the component missing. */
const callDoc = (named: boolean) => ({
  id: "rec-call",
  title: "Release call",
  madeBy: "local",
  hasTimes: true,
  hasAudioCopy: true,
  durationMs: 21 * 60 * SECOND,
  revision: named ? 2 : 0,
  canUndo: named,
  canRedo: false,
  speakers: named
    ? [
        { id: 1, name: "Анна", ordinal: 1 },
        { id: 2, name: null, ordinal: 2 },
      ]
    : [],
  phrases: [
    { id: 1, kind: "speech", startMs: 5 * SECOND, endMs: 9 * SECOND, text: "Всем привет, начинаем созвон по выпуску.", speakerId: named ? 2 : null },
    { id: 2, kind: "speech", startMs: 750 * SECOND, endMs: 760 * SECOND, text: "Решили: выпускаем в пятницу.", speakerId: named ? 1 : null },
  ],
  paragraphs: [
    { phraseIds: [1], speakerId: named ? 2 : null, startMs: 5 * SECOND, endMs: 9 * SECOND },
    { phraseIds: [2], speakerId: named ? 1 : null, startMs: 750 * SECOND, endMs: 760 * SECOND },
  ],
});
const speakersSummaryScreen = (named: boolean): Screen => {
  const base = summaryScreen({
    after: async (page) => {
      if (named) {
        // The names are renamed on the Text tab; the list of speakers stands beside the text.
        await page.getByRole("tab").last().click();
        await page.getByTestId("result-text").waitFor();
      } else {
        await page.getByTestId("speakers-auto").waitFor();
      }
    },
  });
  return {
    ...base,
    state: (s) => {
      const state = base.state(s);
      return {
        ...state,
        replies: {
          ...state.replies,
          open_record_for_item: "rec-call",
          read_record: callDoc(named),
          record_clipboard_text: call,
          open_record_media: null,
          record_key_frames: { hasVideo: false, frames: [] },
          components_statuses: [
            ...tools(),
            component("speakers", "1.0.0", 66, named ? {} : { installed: null, source: null, activeVersion: null, diskBytes: 0, path: null }),
          ],
        },
      };
    },
  };
};

const summaryScreens: Record<string, Screen> = {
  "speakers-summary-named": speakersSummaryScreen(true),
  "speakers-summary-offer": speakersSummaryScreen(false),
  "summary-ready": summaryScreen({}),
  "summary-place": summaryScreen({
    after: async (page) => {
      await page.locator("button.summary-time").last().click();
      await page.locator(".result-at").waitFor();
    },
  }),
  "summary-parts": summaryScreen({
    saved: null,
    hangs: ["run_brief_for_item"],
    after: async (page) => {
      await page.locator(".summary-repeat button").click();
      await page.getByTestId("queue-progress-row").waitFor();
      await page.evaluate(() => {
        const emit = (window as unknown as { __emit: (e: string, p: unknown) => void }).__emit;
        emit("queue-job-progress", { jobId: "job", phase: "brief-part", message: "Part 2 of 5…" });
      });
      await page.locator(".processing-line span").first().waitFor();
    },
  }),
  "summary-failed": summaryScreen({
    saved: null,
    row: { summaryIssue: "summaryFailed", summaryReason: "limit" },
  }),
  "summary-not-configured": summaryScreen({
    saved: null,
    key: "",
    row: { summaryIssue: "summaryNotConfigured" },
  }),
  // Card 212: the record with its tabs, the summary one and the text one.
  "record-tabs-summary": summaryScreen({}),
  "record-tabs-text": summaryScreen({
    after: async (page) => {
      await page.locator("#record-tab-text").click();
      await page.getByTestId("result-text").waitFor();
    },
  }),
  "summary-incomplete": summaryScreen({
    saved: callSummary({ withoutFrames: true, transcriptGaps: true }),
  }),
};

/** The consent window before a start, for one kind of sending (card 100). */
function consentFor(kind: string, host: string, parts: string[]): Screen {
  return {
    state: (s) =>
      backend(s, {
        load_ui_queue_state: { items: six, disk: {} },
        pending_sends: [{ kind, host, local: false, parts }],
      }),
    open: async (page) => {
      await page.getByTestId("queue-row").first().waitFor({ state: "attached" });
      await page.getByTestId("start-queue").click();
      await page.getByRole("dialog").waitFor();
    },
  };
}

/** The choice of the summary service, opened from the add screen (card 100). */
function serviceSetup(after?: (page: Page) => Promise<void>): Screen {
  return {
    state: (s) => backend(s),
    open: async (page) => {
      await page.locator(".scenario-switch label").nth(1).click();
      await page.getByTestId("not-ready").locator("button").click();
      await page.getByRole("dialog").waitFor();
      await after?.(page);
    },
  };
}

/** A failed record for every kind of error (card 101): [name, the stage, what the backend said]. */
const failures: Array<[string, "acquire" | "transcribe", string]> = [
  ["network", "acquire", "yt-dlp failed (exit 1) [other]: ERROR: getaddrinfo failed"],
  ["disk-full", "transcribe", "Failed to write transcript pair: not enough space (os error 112)"],
  ["no-write", "transcribe", "Failed to write transcript pair: Access is denied. (os error 5)"],
  ["no-folder", "acquire", "Choose output folder in Settings"],
  ["component-missing", "acquire", "ffmpeg not found (settings or folder next to app) [componentMissing:ffmpeg]"],
  ["component-broken", "transcribe", "Failed to spawn whisper-cli: not a valid Win32 application (os error 193) [componentBroken:whisper-cli]"],
  ["downloader-outdated", "acquire", "yt-dlp failed (exit 1) [extractorStale]: ERROR: unable to extract"],
  ["link-closed", "acquire", "yt-dlp failed (exit 1) [unavailable]: ERROR: This video is private"],
  ["link-unsupported", "acquire", "yt-dlp failed (exit 1) [unsupported]: ERROR: Unsupported URL"],
  ["site-refused", "acquire", "HTTP Error 403: Forbidden"],
  ["site-down", "acquire", "HTTP Error 503: Service Unavailable"],
  ["ip-blocked", "acquire", "yt-dlp failed (exit 1) [ipBlocked]: ERROR: IP address is blocked"],
  ["botcheck", "acquire", "Sign in to confirm you're not a bot"],
  ["browser-signin", "acquire", "yt-dlp failed (exit 1) [cookieStore]: could not copy cookie database"],
  ["no-audio", "transcribe", "Downloaded media has no audio track."],
  ["bad-key", "transcribe", "Transcription API error 401: Incorrect API key provided: sk-made-up-0000"],
  ["quota", "transcribe", "Transcription API error 429: insufficient_quota"],
  ["service-down", "transcribe", "Transcription API error 503: overloaded"],
  ["file-missing", "acquire", "File not found: D:\\Video\\recipe.mp4"],
  ["work-files", "transcribe", "Missing acquired artifact / browserPrepared payload"],
  ["unknown", "transcribe", "worker stopped: https://example.com/v1?key=made-up-secret"],
];

const errorScreens: Record<string, Screen> = Object.fromEntries(
  failures.map(([name, stageName, detail]) => {
    const failed = { status: "error" as const, attempts: 1, detail };
    const row =
      stageName === "acquire"
        ? link({ acquire: failed })
        : link({ artifact, acquire: stage("done"), transcribe: failed });
    return [
      `error-${name}`,
      {
        ...only(row, {}, async (page) => {
          await page.locator(".record-problem, .record-refused").first().waitFor();
        }),
        skins: ["paper"],
      } satisfies Screen,
    ];
  }),
);

/** A failure a component solves (card 116): the record, with the statuses that decide the button. */
function fix(
  detail: string,
  statuses: ReturnType<typeof tools>,
  own: Partial<AppSettings> = {},
  after?: Screen["open"],
): Screen {
  const row = link({ acquire: { status: "error", attempts: 1, detail } });
  const base = only(row, {}, async (page) => {
    // The words under the buttons are final only once the statuses are read.
    await page.locator('.record-problem[data-fix]:not([data-fix="loading"])').waitFor();
    await after?.(page);
  });
  return {
    ...base,
    state: (s) =>
      backend(
        { ...s, ...own },
        {
          load_ui_queue_state: {
            items: [row],
            disk: { [row.id]: { artifact: "none", browser: "none", briefVideoOutsideWorkDir: false } },
          },
          components_statuses: statuses,
        },
      ),
    skins: ["paper"],
  };
}

const STALE = "yt-dlp failed (exit 1) [extractorStale]: ERROR: [youtube] demo: unable to extract";
const NO_JS = "yt-dlp failed (exit 1) [noJsRuntime]: ERROR: Requested format is not available";
const newer = () => tools({ updateAvailable: true, available: "2027.01.10" });

const fixScreens: Record<string, Screen> = {
  "error-fix-youtube": fix(STALE, newer()),
  "error-fix-install": fix(NO_JS, tools(absent)),
  "error-fix-no-update": fix(STALE, tools()),
  "error-fix-own-path": fix(STALE, tools({ source: "manual", path: null }), {
    ytDlpPath: "D:\\Tools\\yt-dlp.exe",
  }),
  "error-fix-updated": fix(STALE, newer(), {}, async (page) => {
    await page.locator(".record-problem-action button.primary").click();
    await page.locator('.record-problem-action button[title]').waitFor();
  }),
};

/** Made-up secrets of each shape, for the screen with open details. */
const LEAKED = [
  "sk-made-up-123456789",
  "madeUpBearer.value",
  "madeUpQueryToken",
  "AIzaMadeUp0123456789abc",
];

/** The screens for which the settings cannot say the language and the look. */
const asRemembered: Screen["before"] = (page, settings) =>
  page.addInitScript(
    ({ language, theme, skin }) => {
      Object.defineProperty(navigator, "language", { get: () => language });
      Object.defineProperty(navigator, "languages", { get: () => [language] });
      localStorage.setItem("v2t.appearance", JSON.stringify({ theme, skin }));
    },
    { language: settings.uiLanguage, theme: settings.uiTheme, skin: settings.uiSkin },
  );

const stateScreens: Record<string, Screen> = {
  "first-run": {
    state: (s) => backend({ ...s, onboardingCompleted: false }),
    open: async (page) => {
      await page.getByTestId("examples").waitFor();
    },
  },
  "feed-empty": {
    state: (s) => backend(s),
    open: async (page) => {
      await page.locator(".queue-intro h2").waitFor();
      await showFeed(page);
      await page.waitForTimeout(400);
    },
  },
  "error-gpu": {
    ...working(link({ artifact }, "done"), "transcribe_artifact", {
      phase: "whisper",
      message: "[whisper] GPU init failed (driver/SDK mismatch?), falling back to CPU build",
    }),
    skins: ["paper"],
  },
  "error-no-speech": {
    ...only(
      link({
        noSpeech: true,
        transcriptPath: "C:\\Users\\demo\\Documents\\v2t\\reels.txt",
        acquire: stage("done"),
        transcribe: stage("done", "Saved: C:\\Users\\demo\\Documents\\v2t\\reels.txt"),
      }),
    ),
    skins: ["paper"],
  },
  // The details opened, over the whole matrix. The keys are made up and must
  // not be on the picture.
  "error-details": only(
    link({
      artifact,
      acquire: stage("done"),
      transcribe: stage(
        "error",
        `Transcription API error 401: Incorrect API key provided: ${LEAKED[0]}; ` +
          `Authorization: Bearer ${LEAKED[1]}; https://example.com/v1?token=${LEAKED[2]} ${LEAKED[3]}`,
      ),
    }),
    {},
    async (page) => {
      await page.locator(".record-problem details summary").click();
      const html = await page.content();
      const seen = LEAKED.filter((secret) => html.includes(secret));
      if (seen.length > 0) throw new Error(`Keys on the screen: ${seen.join(", ")}`);
    },
  ),
  "error-result-unreadable": {
    ...only(
      link({ transcriptPath: "C:\\Users\\demo\\Documents\\v2t\\reels.txt" }, "done", "done"),
      { failures: { read_record_text: "transcript-too-large: over 5 MB" } },
      async (page) => {
        await page.getByTestId("text-problem").waitFor();
      },
    ),
    skins: ["paper"],
  },
  "error-settings-unread": {
    before: asRemembered,
    state: (s) => ({
      ...backend(s),
      failures: { load_settings: "settings.json: invalid type at line 3" },
    }),
    open: async (page) => {
      await page.getByTestId("settings-load-error").waitFor();
    },
    skins: ["paper"],
  },
  "error-queue-unread": {
    state: (s) => ({
      ...backend(s),
      failures: { load_ui_queue_state: "open queue db: file is not a database" },
    }),
    open: async (page) => {
      await page.getByTestId("queue-load-error").waitFor();
    },
    skins: ["paper"],
  },
};

/** One section of the help (card 105), chosen in its contents. */
const helpSection = (id: string): Screen => ({
  state: (s) => backend(s),
  open: async (page) => {
    await openPlace(page, "open-help");
    await page.getByTestId(`help-nav-${id}`).click();
  },
});

/**
 * Titles and file names of the mock's records are the person's own data, but a person who reads
 * Ukrainian sees Ukrainian examples, and so for Russian and English: one table, by language.
 */
const FIXTURE_WORDS: Array<{ written: string } & Record<"ru" | "uk" | "en", string>> = [
  { written: "Созвон с командой про выпуск", ru: "Созвон с командой про выпуск", uk: "Дзвінок із командою про випуск", en: "Team call about the release" },
  {
    written: "Ролик с очень длинным названием о том, как мы собирали выпуск",
    ru: "Ролик с очень длинным названием о том, как мы собирали выпуск",
    uk: "Ролик із дуже довгою назвою про те, як ми збирали випуск",
    en: "A reel with a very long title about how we put the release together",
  },
  { written: "Как я снимаю неделю роликов за вечер", ru: "Как я снимаю неделю роликов за вечер", uk: "Як я знімаю тиждень роликів за вечір", en: "How I film a week of reels in one evening" },
  { written: "Распаковка новой камеры", ru: "Распаковка новой камеры", uk: "Розпакування нової камери", en: "Unboxing the new camera" },
  { written: "Як я монтую ролик за годину", ru: "Как я монтирую ролик за час", uk: "Як я монтую ролик за годину", en: "How I edit a reel in an hour" },
  { written: "Сирники без борошна — рецепт на швидку руку", ru: "Сырники без муки — рецепт на скорую руку", uk: "Сирники без борошна — рецепт на швидку руку", en: "Pancakes without flour: a quick recipe" },
  {
    written: "обложка для выпуска с очень длинным названием.psd",
    ru: "обложка для выпуска с очень длинным названием.psd",
    uk: "обкладинка для випуску з дуже довгою назвою.psd",
    en: "cover for the release with a very long name.psd",
  },
];

export function localizeFixtures<T>(value: T, language: string): T {
  const lang = language === "uk" || language === "en" ? language : "ru";
  const swap = (s: string) => FIXTURE_WORDS.reduce((out, row) => out.split(row.written).join(row[lang]), s);
  const walk = (v: unknown): unknown => {
    if (typeof v === "string") return swap(v);
    if (Array.isArray(v)) return v.map(walk);
    if (v && typeof v === "object" && Object.getPrototypeOf(v) === Object.prototype) {
      return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, walk(x)]));
    }
    return v;
  };
  return walk(value) as T;
}

const rawScreens: Record<string, Screen> = {
  ...Object.fromEntries(
    ["summary", "files", "internet", "youtube", "limits", "trouble"].map((id) => [
      `help-${id}`,
      helpSection(id),
    ]),
  ),
  ...stateScreens,
  ...errorScreens,
  ...fixScreens,
  ...summaryScreens,
  ...resultScreens,
  ...processingScreens,
  "signin-off": signIn("none"),
  "signin-found": signIn("firefox"),
  "signin-notfound": signIn("firefox", { found: false }),
  "signin-checking": signIn("firefox", { answer: "hang" }),
  "signin-ok": signIn("firefox", { answer: "ok" }),
  "signin-locked": signIn("chrome", { answer: "cookieStoreLocked" }),
  "signin-botcheck": signIn("chrome", { answer: "botCheck" }),
  home: { state: (s) => backend(s) },
  "add-files": {
    state: (s) =>
      backend(
        { ...s, transcriptionMode: "httpApi", apiKey: "made-up" },
        {
          "plugin:dialog|open": "D:\\Folder",
          expand_media_paths: {
            // One file: several would be a job with its own screen (card 139).
            files: picked.slice(0, 1),
            emptyFolders: [],
            skippedNonMedia: [],
            skippedInFolders: 5,
            skippedNames: ["notes.txt", "cover.psd", "plan.xlsx", "a.srt", "b.zip"],
            errors: [],
          },
        },
      ),
    open: async (page) => {
      await page.locator(".queue-toolbar button").nth(1).click();
      await page.getByTestId("skipped-notice").waitFor();
    },
  },
  "add-skipped": {
    state: (s) =>
      backend(s, {
        "plugin:dialog|open": "D:\\Folder",
        expand_media_paths: {
          files: picked.slice(0, 1),
          emptyFolders: [],
          skippedNonMedia: [],
          skippedInFolders: 5,
          skippedNames: ["notes.txt", "обложка для выпуска с очень длинным названием.psd", "plan.xlsx"],
          skippedFolderLinks: 1,
          errors: [],
        },
      }),
    open: async (page) => {
      await page.locator(".queue-toolbar button").nth(1).click();
      await page.locator(".skipped-notice summary").click();
    },
  },
  "add-drag": {
    state: (s) => backend(s),
    open: async (page) => {
      await emitDrag(page, "tauri://drag-enter");
      await page.getByTestId("drop-overlay").waitFor();
    },
  },
  "add-summary": {
    state: (s) => backend({ ...s, geminiApiKey: "made-up" }),
    open: async (page) => {
      await page.locator(".scenario-switch label").nth(1).click();
    },
  },
  // Card 206: the menu "What to save" opened, in the mode Summary (the second state of the main button).
  "add-save-menu": {
    state: (s) => backend({ ...s, geminiApiKey: "made-up", generateBrief: true }),
    open: async (page) => {
      await page.getByTestId("url-input").fill("https://youtu.be/demo\nhttps://youtu.be/demo2");
      await page.locator(".save-menu > button").click();
    },
  },
  // Card 206: a typed link in the mode Get text (the button, with "Only add" beside it).
  "add-link": {
    state: (s) => backend(s),
    open: async (page) => {
      await page.getByTestId("url-input").fill("https://youtu.be/demo");
    },
  },
  "add-playlist": {
    state: (s) => backend(s),
    open: async (page) => {
      await page
        .getByTestId("url-input")
        .fill("https://www.youtube.com/watch?v=demo&list=PLdemo\njust some words");
    },
  },
  "add-missing": {
    state: (s) => backend(s, { check_dependencies: { ...readyDeps, ffmpegFound: false } }),
    open: async (page) => {
      await page.getByTestId("not-ready").waitFor();
    },
  },
  queue: {
    state: withRecords,
    open: async (page) => {
      await page.getByTestId("queue-row").first().waitFor({ state: "attached" });
    },
  },
  // Card 204: the frame at the three widths of the plan (≥1100, 760–1099, <760), and the low window.
  frame: {
    state: withRecords,
    languages: ["en"],
    sizes: [
      { width: 1280, height: 800 },
      { width: 900, height: 700 },
      { width: 800, height: 600 },
      { width: 375, height: 800 },
    ],
    open: async (page) => {
      await page.getByTestId("queue-row").first().waitFor({ state: "attached" });
    },
  },
  // Card 208: the feed grouped by date, the "⋯" of the head open, the search with a result and with none.
  feed: { state: withFeed, open: feedReady },
  "feed-menu": {
    state: withFeed,
    open: async (page) => {
      await feedReady(page);
      await page.locator(".feed-head-menu > button").click();
    },
  },
  "feed-row-menu": {
    state: withFeed,
    open: async (page) => {
      await feedReady(page);
      await page.locator('[data-record="f-today"]').hover();
      await page.locator('[data-record="f-today"]').locator("xpath=following-sibling::*").first().locator("button").click();
    },
  },
  "feed-search": {
    state: withFeed,
    open: async (page) => {
      await feedReady(page);
      await page.locator("#feed-search-input").fill("как");
    },
  },
  "feed-search-empty": {
    state: withFeed,
    open: async (page) => {
      await feedReady(page);
      await page.locator("#feed-search-input").fill("zzzz");
    },
  },
  records: {
    state: withRecords,
    open: async (page) => {
      await page.getByTestId("queue-row").first().waitFor({ state: "attached" });
    },
  },
  "record-done": record("done"),
  // Card 211: the one "Delete record…" and its question.
  "record-delete": {
    ...record("done"),
    open: async (page) => {
      await record("done").open!(page);
      await page.locator(".record-remove button").click();
      await page.getByRole("dialog").waitFor();
    },
  },
  "record-error": record("failed"),
  "record-stopped": record("stopped"),
  "record-reused": record("reused"),
  sheet: {
    state: withRecords,
    open: async (page) => {
      await page.getByTestId("queue-row").first().waitFor({ state: "attached" });
      await showFeed(page);
      await page.waitForTimeout(400);
    },
  },
  clear: {
    state: withRecords,
    open: async (page) => {
      await page.getByTestId("queue-row").first().waitFor({ state: "attached" });
      await showFeed(page);
      await page.locator(".feed-head-menu > button").click();
      await page.getByRole("button", { name: /^(Clear the whole list|Очистить весь список|Очистити весь список)/ }).click();
    },
  },
  consent: consentFor("summary", "generativelanguage.googleapis.com", ["text", "frames", "title"]),
  "consent-recognition": consentFor("recognition", "api.openai.com", ["audio"]),
  "consent-images": consentFor("images", "generativelanguage.googleapis.com", ["images"]),
  "service-choice": serviceSetup(),
  "service-key": serviceSetup(async (page) => {
    await page.locator(".service-choices input").nth(1).check();
    await page.locator('.modal input[type="password"]').fill("made-up-key");
  }),
  "service-failed": {
    ...serviceSetup(async (page) => {
      await page.locator(".service-choices input").nth(1).check();
      await page.locator('.modal input[type="password"]').fill("made-up-key");
      await page.locator(".service-check button").click();
      await page.locator(".service-error").waitFor();
    }),
    state: (s) => ({ ...backend(s), failures: { check_brief_service: "401 Unauthorized" } }),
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
  ...settingsScreens,
  ...componentScreens,
  "send-consents": {
    state: (s) =>
      backend(s, {
        list_send_consents: [
          { kind: "summary", host: "generativelanguage.googleapis.com" },
          { kind: "recognition", host: "api.openai.com" },
        ],
      }),
    open: async (page) => {
      await openSettings(page);
      await page.getByTestId("send-consents").locator("li").nth(1).scrollIntoViewIfNeeded();
    },
  },
  help: {
    state: (s) => backend(s),
    open: async (page) => {
      await openPlace(page, "open-help");
    },
  },
};

/** Every screen, with the examples of the mock written in the language of the screen. */
export const screens: Record<string, Screen> = Object.fromEntries(
  Object.entries(rawScreens).map(([name, screen]) => [
    name,
    { ...screen, state: (settings: AppSettings) => localizeFixtures(screen.state(settings), settings.uiLanguage) },
  ]),
);
