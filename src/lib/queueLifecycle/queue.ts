import type { Outcome, Queue, QueuePorts, QueueSnapshot } from "./types";

const refused: Outcome = { ok: false, reason: "notAllowed" };

export function createQueue(_ports: QueuePorts): Queue {
  const snapshot: QueueSnapshot = {
    items: [],
    load: { status: "loading", error: null },
    running: false,
    busyItemIds: new Set(),
    briefItemIds: new Set(),
  };
  return {
    subscribe: () => () => {},
    getSnapshot: () => snapshot,
    load: async () => {},
    add: () => {},
    setLanguage: () => refused,
    start: async () => refused,
    stop: () => {},
    retry: async () => refused,
    retryBrief: async () => refused,
    cancelBrief: () => {},
    clearDone: () => {},
    clearAll: async () => refused,
    applyBackendEvent: () => {},
  };
}
