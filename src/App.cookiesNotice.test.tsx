/**
 * Card 80: browser cookies only by explicit choice. Whoever had "auto" is told
 * once that it no longer reads a browser.
 */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import App from "./App";
import { SettingsPanel } from "./components/SettingsPanel";
import { applyPreset, reconcileProfileId } from "./lib/profiles";
import { defaultAppSettings, type AppSettings } from "./types/settings";
import en from "./locales/en/common.json";
import ru from "./locales/ru/common.json";
import uk from "./locales/uk/common.json";

let saved: AppSettings[] = [];

function mockBackend(settings: AppSettings) {
  mockWindows("main");
  mockIPC((cmd, args) => {
    if (cmd === "save_settings") {
      saved.push((args as { settings: AppSettings }).settings);
      return null;
    }
    if (cmd === "load_settings") return settings;
    if (cmd === "load_ui_queue_state") return { items: [], disk: {} };
    if (cmd === "list_whisper_models") return [];
    if (cmd === "default_documents_dir") return "C:\\Docs";
    return null;
  });
}

async function settle() {
  await act(async () => {
    await new Promise((r) => setTimeout(r, 30));
  });
}

const stored = (patch: Partial<AppSettings>): AppSettings => ({
  ...defaultAppSettings,
  outputDir: "C:\\Out",
  ...patch,
});

beforeEach(() => {
  saved = [];
  localStorage.clear();
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

describe("the notice about browser cookies", () => {
  it("stays until it is acknowledged, then is saved as acknowledged", async () => {
    mockBackend(stored({ cookiesFromBrowser: "none", cookiesAutoNotice: true }));
    render(<App />);

    const notice = await screen.findByTestId("cookies-auto-notice");
    expect(saved).toEqual([]);

    fireEvent.click(screen.getByRole("button", { name: en.cookies_notice.dismiss }));
    await settle();

    expect(notice).not.toBeInTheDocument();
    expect(saved).toHaveLength(1);
    expect(saved[0].cookiesAutoNotice).toBeFalsy();
    expect(saved[0].cookiesFromBrowser).toBe("none");
  });

  it("is not shown without the mark", async () => {
    mockBackend(stored({}));
    render(<App />);
    await settle();

    expect(screen.queryByTestId("cookies-auto-notice")).not.toBeInTheDocument();
  });

  it("has its texts in en, ru and uk", () => {
    for (const locale of [en, ru, uk]) {
      const notice = (locale as unknown as { cookies_notice?: Record<string, string> })
        .cookies_notice;
      expect(notice?.text).toBeTruthy();
      expect(notice?.dismiss).toBeTruthy();
    }
  });
});

describe("browser cookies are the user's own choice", () => {
  it("are off by default", () => {
    expect(defaultAppSettings.cookiesFromBrowser).toBe("none");
  });

  it("are not offered as Auto", () => {
    render(
      <SettingsPanel
        settings={defaultAppSettings}
        onChange={() => {}}
        onSave={() => {}}
        apiInfo={null}
        onApplyApiSettings={vi.fn()}
        onRegenerateApiToken={vi.fn()}
        onPersistChange={vi.fn().mockResolvedValue(undefined)}
        onChangeAfterWait={() => {}}
        onLanguageChange={() => {}}
        saving={false}
      />,
    );
    // Card 81: a switch, off, instead of a list with "none"; no list until it is on.
    expect(screen.getByRole("checkbox", { name: en.youtube_signin.toggle })).not.toBeChecked();
    expect(screen.queryByLabelText(en.youtube_signin.browser)).not.toBeInTheDocument();  });

  it.each(["simple", "quality", "power"] as const)("are kept by the %s preset", (id) => {
    const mine = stored({ cookiesFromBrowser: "firefox", profileId: "custom" });
    const next = applyPreset(mine, id);
    expect(next.cookiesFromBrowser).toBe("firefox");
    expect(reconcileProfileId(next).profileId).toBe(id);
  });
});
