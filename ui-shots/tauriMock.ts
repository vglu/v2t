/** A stand-in for the Tauri backend: every state of the interface is plain data. */
import type { Page } from "@playwright/test";

export type MockState = {
  /** Answer per command name. A command not named answers `null`. */
  replies: Record<string, unknown>;
  /** Commands that fail, with what they throw: an error text, or an error object. */
  failures?: Record<string, unknown>;
  /** Commands that never answer: the state "still working". */
  hangs?: string[];
};

/** Must run before `page.goto`. */
export async function installTauriMock(page: Page, state: MockState): Promise<void> {
  await page.addInitScript(({ replies, failures, hangs }: MockState) => {
    let nextId = 1;
    const w = window as unknown as Record<string, unknown>;
    w.isTauri = true;
    const callbacks = new Map<number, (event: unknown) => void>();
    const listeners = new Map<string, number[]>();
    const invoked: string[] = [];
    w.__invoked = invoked;
    /** Deliver a backend event, a drag over the window included. */
    w.__emit = (event: string, payload: unknown) => {
      for (const id of listeners.get(event) ?? []) callbacks.get(id)?.({ event, id, payload });
    };
    /** Whether the window listens: an event emitted before that is lost. */
    w.__listening = (event: string) => (listeners.get(event)?.length ?? 0) > 0;
    w.__TAURI_INTERNALS__ = {
      metadata: {
        currentWindow: { label: "main" },
        currentWebview: { windowLabel: "main", label: "main" },
      },
      transformCallback: (callback: (event: unknown) => void) => {
        const id = nextId++;
        callbacks.set(id, callback);
        return id;
      },
      unregisterCallback: (id: number) => callbacks.delete(id),
      convertFileSrc: (path: string) => path,
      invoke: async (cmd: string, args?: { event?: string; handler?: number }) => {
        invoked.push(cmd);
        if (failures && cmd in failures) throw failures[cmd];
        if (hangs?.includes(cmd)) return new Promise(() => {});
        if (cmd === "plugin:event|listen") {
          const event = args?.event ?? "";
          listeners.set(event, [...(listeners.get(event) ?? []), args?.handler ?? 0]);
          return nextId++;
        }
        return cmd in replies ? structuredClone(replies[cmd]) : null;
      },
    };
    w.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
  }, state);
}
