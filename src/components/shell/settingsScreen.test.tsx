/**
 * Card 102: the settings screen. The real <App/> is rendered and only the Tauri
 * transport is replaced, so a save goes through the same chain as in the app.
 */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import App from "../../App";
import enCommon from "../../locales/en/common.json";
import enShell from "../../locales/en/shell.json";
import en from "../../locales/en/settings.json";
import ru from "../../locales/ru/settings.json";
import uk from "../../locales/uk/settings.json";
import { SETTINGS_CATALOG } from "../../lib/settingsCatalog";
import { fieldForError } from "../../lib/settingsFocus";
import { defaultAppSettings, type AppSettings } from "../../types/settings";

/** What the file holds: `load_settings` answers it, `save_settings` replaces it. */
let file: AppSettings;
let saved: AppSettings[] = [];
let failWith: string | null = null;

const words = (en as unknown as { screen: Record<string, string> }).screen;
const catalog = en.catalog;
/** The folders the opener was asked to show. */
let revealed: unknown[] = [];

function mockBackend(patch: Partial<AppSettings> = {}) {
  file = {
    ...defaultAppSettings,
    outputDir: "C:\\Out",
    apiKey: "made-up-api-key",
    geminiApiKey: "made-up-gemini",
    ...patch,
  };
  mockWindows("main");
  mockIPC((cmd, args) => {
    if (cmd === "load_settings") return structuredClone(file);
    if (cmd === "save_settings") {
      if (failWith) throw failWith;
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
    if (cmd === "plugin:opener|reveal_item_in_dir") revealed.push(args);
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

async function start(patch: Partial<AppSettings> = {}) {
  mockBackend(patch);
  render(<App />);
  await settle();
}

async function openSettings(patch: Partial<AppSettings> = {}) {
  await start(patch);
  await click(screen.getByTestId("open-preferences-header"));
}

const setting = (key: string) => {
  const found = document.querySelector<HTMLElement>(`[data-setting="${key}"]`);
  if (!found) throw new Error(`no field ${key} on the screen`);
  return found;
};
const shownIn = (testId: string) =>
  [...screen.getByTestId(testId).querySelectorAll<HTMLElement>("[data-setting]")]
    .map((el) => el.dataset.setting!)
    .sort();
const advancedButton = () => screen.getByTestId("settings-advanced-toggle");
const timestamps = () => within(setting("copyWithTimestamps")).getByRole("checkbox");

beforeEach(() => {
  saved = [];
  revealed = [];
  failWith = null;
  localStorage.clear();
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

describe("the settings screen", () => {
  it("shows exactly the simple fields of the catalogue", async () => {
    await openSettings();
    const simple = Object.values(SETTINGS_CATALOG)
      .filter((e) => e.level === "simple")
      .map((e) => e.key)
      .sort();
    expect(shownIn("settings-simple")).toEqual(simple);
    expect(screen.queryByTestId("settings-advanced")).not.toBeInTheDocument();
    expect(screen.getByText(words.txt_always)).toBeInTheDocument();
    expect(screen.getByText(words.temp_deleted)).toBeInTheDocument();
  });

  it("opens the advanced fields that mean something with these settings", async () => {
    await openSettings();
    await click(advancedButton());
    expect(advancedButton()).toHaveAttribute("aria-expanded", "true");
    const expected = Object.values(SETTINGS_CATALOG)
      .filter((e) => e.level === "advanced" && e.visible(file))
      // The sign-in block of card 81 holds the profile itself.
      .filter((e) => e.key !== "cookiesProfile" && e.key !== "whisperAcceleration")
      .map((e) => e.key)
      .sort();
    // The ready choice of the online service (card 162) is not a field of the catalogue.
    expect(
      shownIn("settings-advanced").filter((k) => k !== "whisperAcceleration" && k !== "cloudService"),
    ).toEqual(expected);
  });

  it("has no way into an old window: everything it did is on this screen", async () => {
    await openSettings();
    await click(advancedButton());
    expect(screen.queryByTestId("settings-open-old")).toBeNull();
    expect(screen.queryByTestId("preferences-sheet")).toBeNull();
  });
});

describe("a field is saved at once and alone", () => {
  it("writes only the changed field, on top of what the file holds now", async () => {
    await openSettings();
    // Someone else (REST, another write) changed the file after it was read.
    file = { ...file, apiModel: "changed-elsewhere" };
    const before = structuredClone(file);

    await click(timestamps());

    expect(saved).toHaveLength(1);
    expect(saved[0]).toEqual({ ...before, copyWithTimestamps: true });
    expect(within(setting("copyWithTimestamps")).getByRole("status")).toHaveTextContent(words.saved);
  });

  it("saves a text field when it is left, and not when it was not changed", async () => {
    await openSettings();
    await click(advancedButton());
    const input = within(setting("filenameTemplate")).getByRole("textbox");

    fireEvent.blur(input);
    await settle();
    expect(saved).toHaveLength(0);

    fireEvent.change(input, { target: { value: "{title}.{ext}" } });
    expect(saved).toHaveLength(0);
    fireEvent.blur(input);
    await settle();
    expect(saved.map((s) => s.filenameTemplate)).toEqual(["{title}.{ext}"]);
  });

  it("does not put a saved secret on the screen and keeps it when another field is saved", async () => {
    await openSettings();
    await click(advancedButton());
    expect(document.body.innerHTML).not.toContain("made-up-api-key");
    await click(timestamps());
    expect(saved[0].apiKey).toBe("made-up-api-key");
    expect(saved[0].geminiApiKey).toBe("made-up-gemini");
  });

  it("saves one part of the REST server and keeps the other parts", async () => {
    await openSettings({
      apiServer: { enabled: true, port: 8788, bearerToken: "made-up-token", allowedFolders: ["C:\\a"] },
    });
    await click(advancedButton());
    const port = within(setting("apiServer")).getByRole("spinbutton");
    fireEvent.change(port, { target: { value: "9000" } });
    fireEvent.blur(port);
    await settle();
    expect(saved[0].apiServer).toEqual({
      enabled: true,
      port: 9000,
      bearerToken: "made-up-token",
      allowedFolders: ["C:\\a"],
    });
  });

  it("shows a failed write, keeps the value, also after leaving, and can repeat", async () => {
    await openSettings();
    await click(advancedButton());
    failWith = "disk is full";
    const input = () => within(setting("filenameTemplate")).getByRole("textbox");
    fireEvent.change(input(), { target: { value: "mine.{ext}" } });
    fireEvent.blur(input());
    await settle();

    const field = () => setting("filenameTemplate");
    expect(within(field()).getByRole("alert")).toHaveTextContent(
      words.save_failed.replace("{{name}}", catalog.filenameTemplate.label),
    );
    expect(input()).toHaveValue("mine.{ext}");
    expect(file.filenameTemplate).toBe(defaultAppSettings.filenameTemplate);

    await click(screen.getByTestId("settings-back"));
    await click(screen.getByTestId("open-preferences-header"));
    if (advancedButton().getAttribute("aria-expanded") !== "true") await click(advancedButton());
    expect(input()).toHaveValue("mine.{ext}");

    failWith = null;
    await click(within(field()).getByRole("button", { name: words.retry }));
    expect(saved.map((s) => s.filenameTemplate)).toEqual(["mine.{ext}"]);
    expect(within(field()).getByRole("status")).toHaveTextContent(words.saved);
  });

  it("takes the Documents folder", async () => {
    await openSettings();
    await click(within(setting("outputDir")).getByRole("button", { name: words.documents }));
    expect(saved.map((s) => s.outputDir)).toEqual(["C:\\Docs"]);
    expect(setting("outputDir")).toHaveTextContent("C:\\Docs");
  });
});

describe("two writes at once", () => {
  it("keeps both changes and the secrets", async () => {
    await openSettings();
    await click(advancedButton());
    // Different fields, and nothing awaited between the two clicks.
    fireEvent.click(timestamps());
    fireEvent.click(within(setting("keepDownloadedVideo")).getByRole("checkbox"));
    await settle();

    expect(saved).toHaveLength(2);
    expect(file).toMatchObject({
      copyWithTimestamps: true,
      keepDownloadedVideo: true,
      apiKey: "made-up-api-key",
      geminiApiKey: "made-up-gemini",
    });
  });
});

describe("what a person sees (QA and personas of card 102)", () => {
  it("orders the sections by how often they are touched: results, speech, summaries, links, look", async () => {
    await openSettings();
    const titles = [...screen.getByTestId("settings-simple").querySelectorAll("h3")]
      .filter((h) => h.parentElement?.classList.contains("settings-group"))
      .map((h) => h.textContent);
    const group = en.screen.group;
    expect(titles).toEqual([
      group.result,
      group.recognition,
      group.summary,
      group.download,
      group.appearance,
    ]);
  });

  it("keeps the language of the interface under the heading of the look", async () => {
    await openSettings();
    const look = screen.getByRole("region", { name: en.screen.group.appearance });
    expect(within(look).getByRole("heading", { name: en.screen.group.appearance })).toBeInTheDocument();
    expect(look.querySelector('[data-setting="uiLanguage"]')).not.toBeNull();
    expect(look.querySelector('[data-setting="uiTheme"]')).not.toBeNull();
  });

  it("opens the results folder", async () => {
    await openSettings();
    await click(within(setting("outputDir")).getByRole("button", { name: words.open_results }));
    await waitFor(() => expect(revealed).toHaveLength(1));
    expect(JSON.stringify(revealed[0])).toContain("C:\\\\Out");
  });

  it("says that changes are saved at once, and 'Saved' in the head for a while", async () => {
    await openSettings();
    const head = () => screen.getByTestId("settings-head");
    expect(head()).toHaveTextContent(words.autosave);
    expect(head()).not.toHaveTextContent(words.saved);
    await click(timestamps());
    expect(head()).toHaveTextContent(words.saved);
    await act(async () => {
      await new Promise((r) => setTimeout(r, 2100));
    });
    expect(head()).not.toHaveTextContent(words.saved);
  });

  it.each([
    ["Failed to write settings: [diskFull] no space", "save_failed_disk_full"],
    ["Failed to write settings: [noAccess] Access is denied.", "save_failed_no_access"],
    ["Failed to write settings: something else", "save_failed"],
  ])("says why a write failed in words, the answer only in details: %s", async (answer, key) => {
    await openSettings();
    failWith = answer;
    await click(timestamps());
    const field = setting("copyWithTimestamps");
    const alert = within(field).getByRole("alert");
    expect(alert).toHaveTextContent(words[key].replace("{{name}}", catalog.copyWithTimestamps.label));
    expect(alert).not.toHaveTextContent("Failed to write");
    expect(field.querySelector("details")).toHaveTextContent(answer);
  });

  it("has the language of the interface here, and no switcher in the frame", async () => {
    await openSettings();
    expect(screen.queryByTestId("header-language-switcher")).toBeNull();
    const field = within(setting("uiLanguage")).getByRole("combobox");
    expect(setting("uiLanguage").closest('[data-testid="settings-simple"]')).not.toBeNull();
    fireEvent.change(field, { target: { value: "en" } });
    await settle();
    expect(field).toHaveValue("en");
    fireEvent.change(field, { target: { value: "auto" } });
    await settle();
    expect(field).toHaveValue("auto");
  });

  it("keeps the warning about the account behind 'More'", async () => {
    await openSettings();
    const field = setting("cookiesFromBrowser");
    expect(field.firstElementChild).toHaveTextContent(words.signin_when);
    const more = within(field).getByText(enCommon.youtube_signin.more).closest("details")!;
    expect(more).not.toHaveAttribute("open");
    expect(more).toHaveTextContent(enCommon.youtube_signin.separate_account);
    expect(more).toHaveTextContent(words.signin_account);
  });

  it("names what is lacking in the foot of the new record, not in a banner", async () => {
    await start({ apiKey: "" });
    expect(screen.queryByTestId("readiness-panel")).toBeNull();
    expect(screen.getByTestId("not-ready")).toHaveTextContent(enShell.add.not_ready.apiKey);
  });
});

describe("from a problem to its field", () => {
  const expectFocused = (key: string) => {
    expect(setting(key)).toHaveClass("setting--found");
    expect(setting(key).contains(document.activeElement)).toBe(true);
  };

  it("leads to the results folder", async () => {
    await start();
    await click(screen.getByRole("button", { name: "Change…" }));
    expectFocused("outputDir");
  });

  it("opens the advanced fields when the field is there", async () => {
    await start({ apiKey: "" });
    const [notReady] = screen.getAllByTestId("not-ready");
    await click(within(notReady).getByRole("button"));
    expect(screen.getByTestId("settings-advanced")).toBeInTheDocument();
    expectFocused("apiKey");
  });

  it("names the field of an error", () => {
    const own = { ...defaultAppSettings, briefProvider: "openaiCompatible" as const };
    expect(fieldForError("badKey", true, defaultAppSettings)).toBe("geminiApiKey");
    expect(fieldForError("badKey", true, own)).toBe("briefApiKey");
    expect(fieldForError("badKey", false, defaultAppSettings)).toBe("apiKey");
    expect(fieldForError("browserSignIn", false, defaultAppSettings)).toBe("cookiesFromBrowser");
    expect(fieldForError("noOutputFolder", false, defaultAppSettings)).toBe("outputDir");
    expect(fieldForError("gpuFallback", false, defaultAppSettings)).toBeUndefined();
  });
});

describe("the words of the screen", () => {
  it("are there in en, ru and uk", () => {
    const keys = Object.keys(words ?? {}).sort();
    expect(keys.length).toBeGreaterThan(0);
    for (const other of [ru, uk]) {
      expect(Object.keys((other as unknown as { screen: object }).screen ?? {}).sort()).toEqual(keys);
    }
  });
});
