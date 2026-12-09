/**
 * Card 96: dropping over the open settings or an open record adds the file and
 * closes nothing. The drop is the Tauri event; a real drag from a file manager
 * is not covered here.
 */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import App from "./App";

/** The settings screen, opened from the header. */
async function openSettings() {
  fireEvent.click(screen.getByTestId("open-preferences-header"));
  await act(() => new Promise<void>((r) => setTimeout(r, 30)));
}
import { defaultAppSettings } from "./types/settings";

const drag = vi.hoisted(() => ({ handler: null as null | ((e: { payload: unknown }) => void) }));

vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({
    onDragDropEvent: async (handler: (e: { payload: unknown }) => void) => {
      drag.handler = handler;
      return () => {};
    },
  }),
}));

const done = {
  id: "old",
  kind: "url",
  source: "https://example.com/old",
  displayLabel: "Old talk",
  language: null,
  acquire: { status: "done", attempts: 1 },
  transcribe: { status: "done", attempts: 1 },
  transcriptPath: "C:\\Out\\old.txt",
};

const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 30)));
const press = async (el: Element) => {
  fireEvent.click(el);
  await settle();
};
const drop = async () => {
  await act(async () =>
    drag.handler!({ payload: { type: "drop", paths: ["D:\\a\\one.mp4"] } }),
  );
  await settle();
};
const rows = () => screen.queryAllByTestId("queue-row");

beforeEach(() => {
  localStorage.clear();
  mockWindows("main");
  mockIPC((cmd) => {
    if (cmd === "load_settings") {
      return { ...defaultAppSettings, outputDir: "C:\\Out", onboardingCompleted: true };
    }
    if (cmd === "load_ui_queue_state") return { items: [done], disk: {} };
    if (cmd === "expand_media_paths") {
      return {
        files: ["D:\\a\\one.mp4"],
        emptyFolders: [],
        skippedNonMedia: [],
        skippedInFolders: 0,
        errors: [],
      };
    }
    if (cmd === "list_whisper_models") return [];
    return null;
  });
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

describe("a drop over what is open", () => {
  it("adds the file and keeps the settings open", async () => {
    render(<App />);
    await settle();
    await openSettings();
    expect(screen.getByTestId("settings-back")).toBeVisible();

    await drop();

    expect(screen.getByTestId("settings-back")).toBeVisible();
    expect(rows()).toHaveLength(2);
  });

  it("adds the file and keeps the record open, also under the settings", async () => {
    render(<App />);
    await settle();
    await press(screen.getByRole("button", { name: /Old talk/ }));
    await openSettings();

    await drop();

    expect(screen.getByTestId("settings-back")).toBeVisible();
    expect(screen.getByTestId("record-title")).toHaveTextContent("Old talk");
    expect(rows()).toHaveLength(2);
  });
});
