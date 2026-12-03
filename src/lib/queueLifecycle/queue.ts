import type { QueueItem, StageState, StageStatus } from "../../types/queue";
import { isUnsupportedMediaUrl } from "../queueUtils";
import type { Holding, Outcome, Queue, QueuePorts, QueueSnapshot } from "./types";

const done: Outcome = { ok: true };
const refused = (reason: Extract<Outcome, { ok: false }>["reason"]): Outcome => ({
  ok: false,
  reason,
});

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

function stage(status: StageStatus, detail?: string): StageState {
  return { status, attempts: 0, detail };
}

function holdingOf(item: QueueItem): Holding | null {
  if (item.browserPrepared) return { browser: item.browserPrepared };
  return item.artifact ? { artifact: item.artifact } : null;
}

export function createQueue(ports: QueuePorts): Queue {
  const { stages, store, log } = ports;

  let items: readonly QueueItem[] = [];
  let load: QueueSnapshot["load"] = { status: "loading", error: null };
  const busy = new Set<string>();
  const listeners = new Set<() => void>();
  let snapshot: QueueSnapshot = takeSnapshot();

  function takeSnapshot(): QueueSnapshot {
    return {
      items,
      load,
      running: false,
      busyItemIds: new Set(busy),
      briefItemIds: new Set(),
    };
  }

  function emit() {
    snapshot = takeSnapshot();
    for (const listener of listeners) listener();
  }

  const find = (id: string) => items.find((it) => it.id === id);

  /** Rows are never mutated: a change replaces the row (I1). */
  function update(id: string, change: (item: QueueItem) => QueueItem) {
    items = items.map((it) => (it.id === id ? change(it) : it));
    emit();
  }

  /** Delete whatever a row holds. Every failure goes to the log. */
  async function releaseFiles(item: QueueItem) {
    const holding = holdingOf(item);
    if (!holding) return;
    const attempt = async (effect: () => Promise<void>) => {
      try {
        await effect();
      } catch (e) {
        log({ kind: "releaseError", message: message(e), label: item.displayLabel });
      }
    };
    if ("browser" in holding) await attempt(() => stages.releaseSlot(item.id));
    await attempt(() => stages.release(item.id, holding));
  }

  return {
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    getSnapshot: () => snapshot,

    async load() {
      const result = await store.load();
      if (result.status === "loaded") items = result.items;
      load = { status: "ready", error: null };
      emit();
    },

    add(sources, language) {
      if (sources.length === 0) return;
      items = [
        ...items,
        ...sources.map((source): QueueItem => {
          const unsupported = source.kind === "url" && isUnsupportedMediaUrl(source.source);
          return {
            ...source,
            id: ports.newId(),
            language,
            acquire: unsupported ? stage("unsupported", "Unsupported") : stage("pending"),
            transcribe: unsupported ? stage("cancelled", "Cancelled") : stage("pending"),
          };
        }),
      ];
      emit();
    },

    setLanguage(itemId, language) {
      const item = find(itemId);
      if (
        !item ||
        item.acquire.status === "running" ||
        item.acquire.status === "unsupported" ||
        item.transcribe.status === "running" ||
        item.transcribe.status === "done"
      ) {
        return refused("notAllowed");
      }
      update(itemId, (it) => ({ ...it, language }));
      return done;
    },

    start: async () => refused("notAllowed"),
    stop: () => {},
    retry: async () => refused("notAllowed"),
    retryBrief: async () => refused("notAllowed"),
    cancelBrief: () => {},

    clearDone() {
      items = items.filter((it) => it.transcribe.status !== "done");
      emit();
    },

    async clearAll() {
      if (busy.size > 0) return refused("busy");
      // Only what was there on the call: rows may be added meanwhile.
      const cleared = items;
      for (const item of cleared) busy.add(item.id);
      emit();
      for (const item of cleared) {
        if (item.transcribe.status !== "done") await releaseFiles(item);
      }
      const ids = new Set(cleared.map((it) => it.id));
      items = items.filter((it) => !ids.has(it.id));
      for (const id of ids) busy.delete(id);
      emit();
      return done;
    },

    applyBackendEvent(event) {
      if (event.type === "playlistResolved") {
        if (event.subtasks.length === 0) return;
        update(event.jobId, (it) => ({
          ...it,
          playlistTitle: event.playlistTitle ?? undefined,
          subtasks: event.subtasks.map((s) => ({ ...s, status: "pending" })),
        }));
        return;
      }
      update(event.jobId, (it) => ({
        ...it,
        subtasks: it.subtasks?.map((s) =>
          s.index === event.subtaskIndex
            ? { ...s, status: event.status, reason: event.reason ?? undefined }
            : s,
        ),
      }));
    },
  };
}
