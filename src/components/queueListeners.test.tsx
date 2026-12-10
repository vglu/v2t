/**
 * Card 131: a Tauri subscription that arrives after the queue was closed is
 * released at once, not kept for the life of the window.
 */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import App from "../App";
import { defaultAppSettings } from "../types/settings";

afterEach(() => {
  cleanup();
  clearMocks();
});

describe("subscriptions of the queue", () => {
  it("are all released when the screen closes before they arrive", async () => {
    const listened = new Map<number, string>();
    const released = new Set<number>();
    let next = 1;
    mockWindows("main");
    mockIPC((cmd, args) => {
      const a = args as { event?: string; eventId?: number };
      if (cmd === "plugin:event|listen") {
        const id = next++;
        listened.set(id, a.event ?? "");
        return new Promise((r) => setTimeout(() => r(id), 5));
      }
      if (cmd === "plugin:event|unlisten") {
        released.add(a.eventId ?? -1);
        return null;
      }
      if (cmd === "load_settings") return { ...defaultAppSettings, outputDir: "C:\\Out" };
      if (cmd === "load_ui_queue_state") return { items: [], disk: {} };
      return null;
    });
    const view = render(<App />);
    await act(async () => {
      await new Promise((r) => setTimeout(r, 1));
    });
    view.unmount();
    await act(async () => {
      await new Promise((r) => setTimeout(r, 150));
    });
    expect(listened.size).toBeGreaterThan(0);
    const kept = [...listened].filter(([id]) => !released.has(id)).map(([, event]) => event);
    expect(kept).toEqual([]);
  });
});
