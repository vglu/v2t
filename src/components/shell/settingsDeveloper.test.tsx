/**
 * Card 104: the developer, pictures and log blocks of the settings screen, and
 * saving the links that did not work. The real <App/> with a replaced transport.
 */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import App from "../../App";
import en from "../../locales/en/settings.json";
import ru from "../../locales/ru/settings.json";
import uk from "../../locales/uk/settings.json";
import { defaultAppSettings, type AppSettings } from "../../types/settings";

const reveal = vi.fn();
vi.mock("@tauri-apps/plugin-opener", () => ({
  revealItemInDir: (path: string) => reveal(path),
  openPath: vi.fn(),
  openUrl: vi.fn(),
}));

let file: AppSettings;
let saved: AppSettings[] = [];
let calls: Array<{ cmd: string; args: unknown }> = [];
/** Why the server cannot start; `null` when it can. */
let bindError: string | null = null;
let running = false;
let queueItems: unknown[] = [];

const catalog = en.catalog as unknown as Record<string, { label: string; hint: string }>;

function mockBackend(patch: Partial<AppSettings>) {
  file = {
    ...defaultAppSettings,
    outputDir: "C:\\Out",
    apiKey: "made-up-api-key",
    hfToken: "made-up-hf",
    ...patch,
  };
  const info = () => ({
    enabled: file.apiServer.enabled,
    running,
    port: file.apiServer.port,
    bearerToken: file.apiServer.bearerToken,
    baseUrl: `http://127.0.0.1:${file.apiServer.port}`,
  });
  const apply = () => {
    running = false;
    // As Rust does: the first token is written before the port is taken.
    if (file.apiServer.enabled && !file.apiServer.bearerToken) {
      file = { ...file, apiServer: { ...file.apiServer, bearerToken: "first-token" } };
    }
    if (file.apiServer.enabled && bindError) throw bindError;
    running = file.apiServer.enabled;
    return info();
  };
  mockWindows("main");
  mockIPC((cmd, args) => {
    calls.push({ cmd, args });
    if (cmd === "load_settings") return structuredClone(file);
    if (cmd === "save_settings") {
      file = structuredClone((args as { settings: AppSettings }).settings);
      saved.push(file);
      return null;
    }
    if (cmd === "get_api_server_info") return info();
    if (cmd === "api_server_apply") return apply();
    if (cmd === "api_server_regenerate_token") {
      file = { ...file, apiServer: { ...file.apiServer, bearerToken: "rotated-token" } };
      return apply();
    }
    if (cmd === "check_dependencies") {
      return { ffmpegFound: true, ytDlpFound: true, whisperCliFound: true, whisperModelReady: true };
    }
    if (cmd === "load_ui_queue_state") return { items: queueItems, disk: {} };
    if (cmd === "save_failed_links") return 1;
    if (cmd === "plugin:app|version") return "3.0.0";
    if (cmd === "list_send_consents" || cmd === "list_whisper_models") return [];
    if (cmd === "default_documents_dir") return "C:\\Docs";
    if (cmd === "plugin:dialog|open") return "C:\\Picked";
    return null;
  });
}

/** A refused start as Rust words it: the question at the end is always there. */
const refusal = (port: number, reason: string) =>
  `bind 127.0.0.1:${port}: ${reason} (is the port already in use?)`;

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
const list = (key: string) => within(screen.getByTestId(`list-apiServer.${key}`));
const button = (name: string) => within(setting("apiServer")).getByRole("button", { name });

const server = (over: Partial<AppSettings["apiServer"]> = {}): Partial<AppSettings> => ({
  apiServer: {
    enabled: true,
    port: 8788,
    bearerToken: "made-up-token",
    webhookAllowedHosts: ["hooks.example.com"],
    allowedFolders: ["D:\\media"],
    ...over,
  },
});

async function add(key: string, value: string) {
  fireEvent.change(list(key).getByRole("textbox"), { target: { value } });
  await click(list(key).getByRole("button", { name: "Add" }));
}

beforeEach(() => {
  saved = [];
  calls = [];
  bindError = null;
  running = false;
  queueItems = [];
  reveal.mockReset();
  localStorage.clear();
  vi.spyOn(window.navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Windows NT 10.0)");
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  vi.restoreAllMocks();
});

describe("REST: the token", () => {
  it("is not on the screen until asked for", async () => {
    running = true;
    await openAdvanced(server());
    expect(screen.queryByDisplayValue("made-up-token")).toBeNull();
    await click(button("Show"));
    expect(screen.getByTestId("rest-token")).toHaveValue("made-up-token");
    await click(button("Hide"));
    expect(screen.queryByDisplayValue("made-up-token")).toBeNull();
  });

  it("is copied without being shown", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.assign(navigator, { clipboard: { writeText } });
    await openAdvanced(server());
    await click(button("Copy"));
    expect(writeText).toHaveBeenCalledWith("made-up-token");
    expect(screen.queryByDisplayValue("made-up-token")).toBeNull();
  });

  it("stays hidden when it could not be copied", async () => {
    const writeText = vi.fn().mockRejectedValue(new Error("denied"));
    Object.assign(navigator, { clipboard: { writeText } });
    await openAdvanced(server());
    await click(button("Copy"));
    expect(setting("apiServer")).toHaveTextContent("Could not copy");
    expect(screen.queryByDisplayValue("made-up-token")).toBeNull();
  });

  it("is shown after a new one is made, with what that means", async () => {
    await openAdvanced(server());
    expect(setting("apiServer")).not.toHaveTextContent("The old token no longer works");
    await click(button("New token"));
    expect(screen.getByTestId("rest-token")).toHaveValue("rotated-token");
    expect(setting("apiServer")).toHaveTextContent("shown on screen once; copy it");
    expect(setting("apiServer")).toHaveTextContent("The old token no longer works");
    expect(saved).toHaveLength(0);
  });

  /** Writes made after the token appeared: the next field, then the header. */
  async function saveOtherThings() {
    const port = within(setting("apiServer")).getByRole("spinbutton");
    fireEvent.change(port, { target: { value: "9999" } });
    fireEvent.blur(port);
    await settle();
    const last = () => saved[saved.length - 1];
    expect(last().apiServer.port).toBe(9999);
    const byField = last().apiServer.bearerToken;
    fireEvent.change(screen.getByTestId("header-language-switcher"), { target: { value: "de" } });
    await settle();
    expect(last().uiLanguage).toBe("de");
    return [byField, last().apiServer.bearerToken];
  }

  it.each([
    ["the first one, made by turning the server on", null],
    ["the first one, when the server then fails to start", "bind failed"],
  ])("is kept on later saves: %s", async (_name, error) => {
    await openAdvanced(server({ enabled: false, bearerToken: "" }));
    bindError = error;
    await click(within(setting("apiServer")).getByRole("checkbox"));
    expect(await saveOtherThings()).toEqual(["first-token", "first-token"]);
  });

  it("is kept on later saves when the restart after a new one fails", async () => {
    running = true;
    await openAdvanced(server());
    bindError = "bind failed";
    await click(button("New token"));
    expect(screen.getByTestId("rest-status")).toHaveTextContent("bind failed");
    expect(await saveOtherThings()).toEqual(["rotated-token", "rotated-token"]);
  });
});

describe("REST: the state", () => {
  it("says off, with the version, and neither is in the header", async () => {
    await openAdvanced();
    expect(screen.getByTestId("rest-status")).toHaveTextContent("Off");
    expect(screen.getByTestId("rest-version")).toHaveTextContent("3.0.0");
    expect(screen.queryByTestId("api-status")).toBeNull();
    expect(document.querySelector(".app-header")).not.toHaveTextContent("3.0.0");
    expect(calls.map((c) => c.cmd)).not.toContain("api_server_apply");
  });

  it("says the port it runs on, with the description link", async () => {
    running = true;
    await openAdvanced(server());
    expect(screen.getByTestId("rest-status")).toHaveTextContent("Running on port 8788");
    expect(within(setting("apiServer")).getByRole("link")).toHaveAttribute(
      "href",
      "http://127.0.0.1:8788/v1/docs",
    );
    expect(screen.queryByTestId("api-status")).toBeNull();
  });

  it("shows why a taken port stopped it, after a field is saved", async () => {
    running = true;
    await openAdvanced(server());
    bindError = refusal(9000, "os error 10048");
    const port = within(setting("apiServer")).getByRole("spinbutton");
    fireEvent.change(port, { target: { value: "9000" } });
    fireEvent.blur(port);
    await settle();
    const status = screen.getByTestId("rest-status");
    expect(status).toHaveTextContent("The port is taken");
    expect(status).toHaveTextContent("bind 127.0.0.1:9000");
  });

  it.each([
    ["Windows", "Only one usage of each socket address is permitted. (os error 10048)"],
    ["Linux", "Address already in use (os error 98)"],
    ["macOS", "Address already in use (os error 48)"],
  ])("calls the port taken: %s", async (_name, reason) => {
    bindError = refusal(8788, reason);
    await openAdvanced(server());
    expect(screen.getByTestId("rest-status")).toHaveTextContent("The port is taken");
  });

  it.each([
    ["An attempt was made to access a socket in a forbidden way. (os error 10013)", "denied"],
    ["Permission denied (os error 13)", "denied"],
    ["The requested address is not valid in its context. (os error 10049)", "under “Details”"],
  ])("does not call the port taken: %s", async (reason, words) => {
    bindError = refusal(8788, reason);
    await openAdvanced(server());
    const status = screen.getByTestId("rest-status");
    expect(status).toHaveTextContent(words);
    expect(status).not.toHaveTextContent("is taken");
    expect(status).not.toHaveTextContent("for example 8789");
  });

  it("says the server is not running, what to do, and marks the port", async () => {
    bindError = refusal(8788, "os error 10048");
    await openAdvanced(server());
    const box = within(setting("apiServer"));
    expect(box.getByRole("checkbox")).toBeChecked();
    const status = screen.getByTestId("rest-status");
    expect(status).toHaveTextContent("The server is not running");
    expect(status).toHaveTextContent("for example 8789, and press “Restart server”");
    expect(box.getByRole("spinbutton")).toHaveAttribute("aria-invalid", "true");
    const details = status.querySelector("details")!;
    expect(details.open).toBe(false);
    expect(details).toHaveTextContent("os error 10048");
    expect(setting("apiServer")).not.toHaveTextContent("Off by default");
  });

  it("says it is off by default only while it is off", async () => {
    await openAdvanced();
    expect(setting("apiServer")).toHaveTextContent("Off by default");
    expect(setting("apiServer")).toHaveTextContent("description opens when REST is on");
  });

  it("starts with who needs it, then the version, the state and the switch", async () => {
    await openAdvanced();
    const text = setting("apiServer").textContent!;
    expect(text.startsWith("Needed only if you connect another program")).toBe(true);
    const at = [
      screen.getByTestId("rest-version"),
      screen.getByTestId("rest-status"),
      within(setting("apiServer")).getByRole("checkbox"),
    ];
    for (const [i, next] of at.slice(1).entries()) {
      expect(at[i].compareDocumentPosition(next)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
    }
    expect(setting("apiServer")).toHaveTextContent("About");
  });

  it("gives the address and an example call without the real token", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.assign(navigator, { clipboard: { writeText } });
    running = true;
    await openAdvanced(server());
    expect(screen.getByTestId("rest-address")).toHaveTextContent("http://127.0.0.1:8788");
    await click(button("Copy address"));
    expect(writeText).toHaveBeenCalledWith("http://127.0.0.1:8788");
    expect(screen.getByTestId("rest-example").textContent).toBe(
      'curl.exe -H "Authorization: Bearer <your token>" http://127.0.0.1:8788/v1/health',
    );
  });

  it("finds out why a server that did not start at launch is not running", async () => {
    bindError = refusal(8788, "os error 10048");
    await openAdvanced(server());
    expect(screen.getByTestId("rest-status")).toHaveTextContent("bind 127.0.0.1:8788");
    bindError = null;
    await click(button("Restart server"));
    expect(screen.getByTestId("rest-status")).toHaveTextContent("Running on port 8788");
  });
});

describe("REST: saved one field at a time", () => {
  it.each([
    ["enabled", { enabled: false }],
    ["port", { port: 9000 }],
  ] as const)("%s", async (name, expected) => {
    running = true;
    await openAdvanced(server());
    const before = structuredClone(file);
    const box = within(setting("apiServer"));
    if (name === "enabled") fireEvent.click(box.getByRole("checkbox"));
    else {
      fireEvent.change(box.getByRole("spinbutton"), { target: { value: "9000" } });
      fireEvent.blur(box.getByRole("spinbutton"));
    }
    await settle();
    expect(saved).toHaveLength(1);
    expect(saved[0]).toEqual({ ...before, apiServer: { ...before.apiServer, ...expected } });
    expect(calls.map((c) => c.cmd)).toContain("api_server_apply");
  });

  it("labels every part", async () => {
    await openAdvanced(server());
    for (const id of [
      "apiServerEnabled",
      "apiServerPort",
      "apiServerToken",
      "apiServerWebhookHosts",
      "apiServerAllowedFolders",
    ]) {
      expect(setting("apiServer")).toHaveTextContent(catalog[id].label);
      expect(setting("apiServer")).toHaveTextContent(catalog[id].hint);
    }
  });
});

describe.each([
  ["webhookAllowedHosts", "hooks.example.com", "n8n.local", "http://n8n.local:5678/x"],
  ["allowedFolders", "D:\\media", "E:\\in", "media\\in"],
] as const)("the list %s", (key, first, good, bad) => {
  it("adds an entry and writes only the list", async () => {
    await openAdvanced(server());
    const before = structuredClone(file);
    await add(key, `  ${good} `);
    expect(saved).toHaveLength(1);
    expect(saved[0]).toEqual({
      ...before,
      apiServer: { ...before.apiServer, [key]: [first, good] },
    });
    expect(list(key).getByRole("textbox")).toHaveValue("");
  });

  it("removes an entry", async () => {
    await openAdvanced(server());
    await click(list(key).getByRole("button", { name: `Remove ${first}` }));
    expect(saved[0].apiServer[key]).toEqual([]);
    expect(saved[0].apiServer.bearerToken).toBe("made-up-token");
  });

  it.each([bad, first])("refuses %s with a reason and writes nothing", async (entry) => {
    await openAdvanced(server());
    await add(key, entry);
    expect(list(key).getByRole("alert")).not.toBeEmptyDOMElement();
    expect(list(key).getByRole("textbox")).toHaveValue(entry);
    expect(saved).toHaveLength(0);
  });
});

describe("webhook addresses inside the network", () => {
  it.each(["10.0.0.5", "192.168.1.5", "169.254.169.254", "127.0.0.2", "172.16.0.1", "localhost"])(
    "warns about %s",
    async (host) => {
      await openAdvanced(server({ webhookAllowedHosts: [host] }));
      expect(list("webhookAllowedHosts").getByTestId("inside-network")).toHaveTextContent(host);
    },
  );

  it("says nothing about outside ones, and shows the example as an example", async () => {
    await openAdvanced(server({ webhookAllowedHosts: ["hooks.example.com", "172.32.0.1"] }));
    expect(screen.queryByTestId("inside-network")).toBeNull();
    expect(list("webhookAllowedHosts").getByRole("textbox")).toHaveAttribute(
      "placeholder",
      "e.g. hooks.example.com",
    );
  });
});

describe("the words for a person", () => {
  it("names the token and the webhook list without jargon, and where the token is", () => {
    expect(ru.catalog.apiServerToken.label).toBe("Токен доступа");
    expect(ru.catalog.apiServerToken.hint).toContain("Хранится на этом компьютере");
    expect(ru.catalog.apiServerWebhookHosts.label).toBe(
      "Адреса, куда v2t может отправлять уведомления (webhook)",
    );
    expect(ru.catalog.apiServerPort.hint).toBe("Номер порта (если занят — выберите другой).");
    expect(ru.catalog.apiServerAllowedFolders.label).toBe(
      "Из каких папок REST читает файлы и куда пишет результат",
    );
  });
});

describe("the list of folders", () => {
  it("takes one from the dialog", async () => {
    await openAdvanced(server());
    await click(list("allowedFolders").getByRole("button", { name: /Choose/ }));
    expect(saved[0].apiServer.allowedFolders).toEqual(["D:\\media", "C:\\Picked"]);
  });
});

describe("pictures and documents", () => {
  it.each([
    ["visionMode", {}, "gemini"],
    ["geminiModel", { visionMode: "gemini" as const }, "gemini-2.5-flash-lite"],
  ] as const)("%s is saved alone", async (key, patch, value) => {
    await openAdvanced(patch);
    const before = structuredClone(file);
    expect(setting(key)).toHaveTextContent(catalog[key].label);
    expect(setting(key)).toHaveTextContent(catalog[key].hint);
    fireEvent.change(within(setting(key)).getByRole("combobox"), { target: { value } });
    await settle();
    expect(saved).toEqual([{ ...before, [key]: value }]);
  });

  it("says a key is needed and takes there", async () => {
    await openAdvanced({ visionMode: "gemini", geminiApiKey: "" });
    expect(setting("visionMode")).toHaveTextContent(
      (en.screen.reason as Record<string, string>).visionNeedsKey,
    );
    await click(within(setting("visionMode")).getByRole("button", { name: /Go to/ }));
    expect(setting("geminiApiKey")).toContainElement(document.activeElement as HTMLElement);
  });
});

describe("the log block", () => {
  it("opens the log file and copies the log", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.assign(navigator, { clipboard: { writeText } });
    await openAdvanced();
    const log = within(screen.getByTestId("settings-log"));
    await click(log.getByRole("button", { name: "Open log file" }));
    expect(calls.map((c) => c.cmd)).toContain("open_session_log");
    await click(log.getByRole("button", { name: "Copy log" }));
    expect(writeText).toHaveBeenCalledTimes(1);
  });
});

describe("saving the links that did not work", () => {
  it("writes into the results folder and shows the file there", async () => {
    queueItems = [
      {
        id: "bad",
        kind: "url",
        source: "https://youtu.be/demo",
        displayLabel: "youtu.be/demo",
        language: null,
        acquire: { status: "error", attempts: 1, detail: "HTTP 403" },
        transcribe: { status: "pending", attempts: 0 },
      },
    ];
    mockBackend({});
    render(<App />);
    await settle();
    expect(document.querySelector(".broken-links-save input")).toBeNull();
    await click(screen.getByTestId("save-broken-links"));
    const call = calls.find((c) => c.cmd === "save_failed_links")!;
    expect(call.args).toMatchObject({
      linksFilePath: "C:\\Out\\broken_links.txt",
      failedUrls: ["https://youtu.be/demo"],
    });
    expect(screen.getByTestId("broken-links-result")).toHaveTextContent("C:\\Out\\broken_links.txt");
    await click(screen.getByRole("button", { name: "Show in folder" }));
    expect(reveal).toHaveBeenCalledWith("C:\\Out\\broken_links.txt");
  });
});

describe("words", () => {
  it("has the new lines in en, ru and uk", () => {
    for (const locale of [en, ru, uk]) {
      const s = locale.screen as unknown as Record<string, Record<string, string>>;
      expect(Object.keys(s.rest).sort()).toEqual(
        Object.keys((en.screen as unknown as Record<string, object>).rest).sort(),
      );
      expect(s.log.open).toBeTruthy();
      expect(s.reason.visionNeedsKey).toBeTruthy();
    }
  });
});
