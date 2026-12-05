/** Card 101: no key or token reaches the journal, its file or the screen. */
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import "../i18n";
import { type AppSettings, defaultAppSettings } from "../types/settings";
import { QueueLoadError } from "./QueueLoadError";
import { QueuePanel } from "./QueuePanel";
import { SettingsLoadError } from "./SettingsNotices";
import { SubtaskRow } from "./SubtaskRow";

/** Made-up secrets of each shape: sk-, AIza, Bearer, a token in a query. */
const SECRETS = [
  "sk-made-up-123456789",
  "AIzaMadeUp0123456789abc",
  "madeUpBearer.value",
  "madeUpQueryToken",
];
const LEAKY =
  `refused: ${SECRETS[0]} ${SECRETS[1]} Authorization: Bearer ${SECRETS[2]} ` +
  `https://a.example/v1?token=${SECRETS[3]}`;

const clean = (text: string) => {
  for (const secret of SECRETS) expect(text).not.toContain(secret);
};

const settings: AppSettings = {
  ...defaultAppSettings,
  outputDir: "C:\\Out",
  transcriptionMode: "localWhisper",
  geminiApiKey: "made-up",
};

let journal: string[] = [];
let replies: Record<string, () => unknown> = {};

const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 30)));
const press = async (el: Element) => {
  fireEvent.click(el);
  await settle();
};

beforeEach(() => {
  journal = [];
  replies = {};
  mockWindows("main");
  mockIPC((cmd, args) => {
    if (cmd === "session_log_append_ui") journal.push((args as { message: string }).message);
    if (cmd === "load_ui_queue_state" && !replies[cmd]) return { items: [], disk: {} };
    return replies[cmd]?.() ?? null;
  });
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

async function open() {
  render(<QueuePanel settings={settings} readinessComplete={true} ytDlpAvailable={true} />);
  await settle();
}

describe("the journal and its file", () => {
  it("keeps no key of a failed stage", async () => {
    replies.acquire_media_item = () => Promise.reject(LEAKY);
    await open();
    fireEvent.change(screen.getByTestId("url-input"), {
      target: { value: "https://example.com/a" },
    });
    await press(screen.getByTestId("start-queue"));

    expect(journal.join("\n")).toContain("refused:");
    clean(journal.join("\n"));
    clean(screen.getByTestId("queue-log").textContent ?? "");
  });

  it("keeps no key in the words of a failed summary", async () => {
    replies["plugin:dialog|open"] = () => "D:\\call.srt";
    replies.run_brief_for_item = () => Promise.reject(LEAKY);
    await open();
    await press(screen.getByRole("radio", { name: /^Summary/ }));
    await press(screen.getByRole("button", { name: "From ready text or subtitles…" }));

    const shown = screen.getByTestId("file-summary").textContent ?? "";
    expect(shown).toContain("refused:");
    clean(shown);
    clean(journal.join("\n"));
  });
});

describe("the details on the screen", () => {
  const markup = () => document.body.innerHTML;

  it("of a queue that was not read", () => {
    render(<QueueLoadError details={LEAKY} retrying={false} retryDisabled={false} onRetry={() => {}} />);
    expect(markup()).toContain("refused:");
    clean(markup());
  });

  it("of settings that were not read", () => {
    render(<SettingsLoadError details={LEAKY} retrying={false} onRetry={() => {}} />);
    expect(markup()).toContain("refused:");
    clean(markup());
  });

  it("of a video inside a playlist", () => {
    render(
      <SubtaskRow
        subtask={{
          id: "v1",
          index: 1,
          title: "One",
          originalUrl: "https://youtu.be/v1",
          status: "error",
          reason: `HTTP Error 403 ${LEAKY}`,
        }}
        isActive={false}
        onOpen={() => {}}
        onRetry={() => {}}
      />,
    );
    expect(markup()).toContain("refused:");
    clean(markup());
  });
});
