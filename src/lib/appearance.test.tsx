/** Card 94: theme and skin come from the settings, "auto" and "system" follow the OS. */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import App from "../App";
import indexHtml from "../../index.html?raw";
import { defaultAppSettings, type AppSettings, type UiSkin, type UiTheme } from "../types/settings";
import { applyAppearance, resolveAppearance } from "./appearance";

/** An OS colour scheme the test can switch. */
function fakeSystem(dark: boolean) {
  const listeners = new Set<() => void>();
  const query = {
    get matches() {
      return dark;
    },
    addEventListener: (_: string, fn: () => void) => listeners.add(fn),
    removeEventListener: (_: string, fn: () => void) => listeners.delete(fn),
  };
  window.matchMedia = () => query as unknown as MediaQueryList;
  return {
    set(next: boolean) {
      dark = next;
      listeners.forEach((fn) => fn());
    },
  };
}

const root = document.documentElement;
const look = () => `${root.dataset.skin}/${root.dataset.mode}`;
const originalMatchMedia = window.matchMedia;

beforeEach(() => {
  localStorage.clear();
  delete root.dataset.skin;
  delete root.dataset.mode;
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  window.matchMedia = originalMatchMedia;
});

describe("resolveAppearance", () => {
  const cases: Array<[UiTheme, UiSkin, boolean, string]> = [
    ["system", "auto", false, "paper/light"],
    ["system", "auto", true, "studio/dark"],
    ["light", "auto", true, "paper/light"],
    ["dark", "auto", false, "studio/dark"],
    ["dark", "paper", false, "paper/dark"],
    ["light", "studio", true, "studio/light"],
  ];
  it.each(cases)("theme %s, skin %s, system dark %s -> %s", (theme, skin, dark, expected) => {
    const { skin: s, mode } = resolveAppearance(theme, skin, dark);
    expect(`${s}/${mode}`).toBe(expected);
  });
});

describe("applyAppearance", () => {
  it("follows the OS while the theme is system, and stops when released", () => {
    const system = fakeSystem(false);
    const release = applyAppearance("system", "auto");
    expect(look()).toBe("paper/light");
    system.set(true);
    expect(look()).toBe("studio/dark");
    release();
    system.set(false);
    expect(look()).toBe("studio/dark");
  });

  it("keeps a chosen theme when the OS changes", () => {
    const system = fakeSystem(false);
    applyAppearance("dark", "paper");
    system.set(false);
    expect(look()).toBe("paper/dark");
  });

  it("index.html shows the remembered look before the application loads", () => {
    const script = /<script>([\s\S]*?)<\/script>/.exec(indexHtml)?.[1];
    expect(script).toBeTruthy();
    for (const [theme, skin, dark] of [
      ["system", "auto", true],
      ["system", "auto", false],
      ["dark", "paper", false],
      ["light", "studio", true],
    ] as Array<[UiTheme, UiSkin, boolean]>) {
      fakeSystem(dark);
      applyAppearance(theme, skin)();
      const expected = look();
      delete root.dataset.skin;
      delete root.dataset.mode;
      new Function(script!)();
      expect(look()).toBe(expected);
    }
  });
});

describe("the application", () => {
  function mockBackend(settings: AppSettings, saved: AppSettings[] = []) {
    mockWindows("main");
    mockIPC((cmd, args) => {
      if (cmd === "save_settings") {
        saved.push((args as { settings: AppSettings }).settings);
        return null;
      }
      if (cmd === "load_settings") return saved[saved.length - 1] ?? settings;
      if (cmd === "load_ui_queue_state") return { items: [], disk: {} };
      if (cmd === "list_whisper_models") return [];
      if (cmd === "default_documents_dir") return "C:\\Docs";
      return null;
    });
  }
  const settle = () =>
    act(async () => {
      await new Promise((r) => setTimeout(r, 30));
    });

  it("shows the saved theme and skin, and saves a new choice from the settings screen", async () => {
    fakeSystem(false);
    const saved: AppSettings[] = [];
    mockBackend({ ...defaultAppSettings, outputDir: "C:\\Out", uiTheme: "dark", uiSkin: "paper" }, saved);
    render(<App />);
    await settle();
    expect(look()).toBe("paper/dark");

    fireEvent.click(screen.getByTestId("open-preferences-header"));
    await settle();
    // The screen saves one field at a time.
    for (const [key, value] of [["uiTheme", "light"], ["uiSkin", "studio"]]) {
      const field = document.querySelector<HTMLElement>(`[data-setting="${key}"]`)!;
      fireEvent.change(within(field).getByRole("combobox"), { target: { value } });
      await settle();
    }

    expect(saved[saved.length - 1]).toMatchObject({ uiTheme: "light", uiSkin: "studio" });
    expect(look()).toBe("studio/light");
  });
});
