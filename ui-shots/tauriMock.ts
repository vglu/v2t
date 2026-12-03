/** A stand-in for the Tauri backend: every state of the interface is plain data. */
import type { Page } from "@playwright/test";

export type MockState = {
  /** Answer per command name. A command not named answers `null`. */
  replies: Record<string, unknown>;
  /** Commands that fail, with their error text. */
  failures?: Record<string, string>;
};

/** Must run before `page.goto`. */
export async function installTauriMock(page: Page, state: MockState): Promise<void> {
  await page.addInitScript(({ replies, failures }: MockState) => {
    let nextId = 1;
    const w = window as unknown as Record<string, unknown>;
    w.isTauri = true;
    w.__TAURI_INTERNALS__ = {
      metadata: {
        currentWindow: { label: "main" },
        currentWebview: { windowLabel: "main", label: "main" },
      },
      transformCallback: () => nextId++,
      unregisterCallback: () => {},
      convertFileSrc: (path: string) => path,
      invoke: async (cmd: string) => {
        if (failures && cmd in failures) throw failures[cmd];
        if (cmd === "plugin:event|listen") return nextId++;
        return cmd in replies ? structuredClone(replies[cmd]) : null;
      },
    };
    w.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
  }, state);
}
