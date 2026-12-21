/** Card 105: help from the header, and its links into the settings screen. */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import App from "./App";
import { HELP_LINKS } from "./lib/helpContent";
import { defaultAppSettings } from "./types/settings";

async function settle() {
  await act(async () => {
    await new Promise((r) => setTimeout(r, 30));
  });
}

async function click(element: HTMLElement) {
  fireEvent.click(element);
  await settle();
}

beforeEach(() => {
  localStorage.clear();
  mockWindows("main");
  mockIPC((cmd) => {
    if (cmd === "load_settings") return { ...defaultAppSettings, outputDir: "C:\\Out" };
    if (cmd === "load_ui_queue_state") return { items: [], disk: {} };
    if (cmd === "list_whisper_models") return [];
    if (cmd === "default_documents_dir") return "C:\\Docs";
    return null;
  });
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

describe("help in the app", () => {
  it("has one button of help in the left column; the guide is gone", async () => {
    render(<App />);
    await settle();

    const column = within(document.querySelector<HTMLElement>(".side-host")!);
    expect(column.getAllByRole("button", { name: /help|guide/i })).toHaveLength(1);
    await click(screen.getByTestId("open-help"));
    expect(screen.getByTestId("help-open-preferences")).toBeVisible();
    expect(screen.queryByTestId("help-open-setup")).toBeNull();
  });

  it.each([...new Set(HELP_LINKS)])("opens the settings on the field %s", async (key) => {
    render(<App />);
    await settle();
    await click(screen.getByTestId("open-help"));
    await click(document.querySelector<HTMLElement>(`[data-help-setting="${key}"]`)!);

    expect(screen.queryByTestId("help-sheet")).toBeNull();
    const field = document.querySelector(`[data-setting="${key}"]`);
    expect(field).not.toBeNull();
    expect(field).toHaveClass("setting--found");
    expect(field!.contains(document.activeElement)).toBe(true);
  });
});
