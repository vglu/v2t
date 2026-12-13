import type { QueueItem, Scenario, StageState, StageStatus } from "../../types/queue";
import type { AppSettings } from "../../types/settings";
import { summaryReasonOf } from "../briefResult";
import { briefServiceReady } from "../briefService";
import { isUnsupportedMediaUrl } from "../queueUtils";
import { missingFor } from "./readiness";
import { restore } from "./restore";
import { type Host, holdingOf, jobRef, pump, releaseSlot, type Run, track } from "./scheduler";
import type { Outcome, Queue, QueuePorts, QueueSnapshot, StoreLoad } from "./types";

const done: Outcome = { ok: true };
const refused = (reason: Extract<Outcome, { ok: false }>["reason"]): Outcome => ({
  ok: false,
  reason,
});

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

function stage(status: StageStatus, detail?: string): StageState {
  return { status, attempts: 0, detail };
}

const hasPendingWork = (item: QueueItem) =>
  item.acquire.status === "pending" ||
  item.acquire.status === "waiting" ||
  (item.acquire.status === "done" && item.transcribe.status === "pending");

/**
 * Item id → job index: the row's own, else the first number no row of the queue
 * holds. Two rows never share one, so `{index}` stays unique.
 */
function jobIndexes(items: readonly QueueItem[]): ReadonlyMap<string, number> {
  const taken = new Set(items.map((it) => it.jobIndex));
  let free = 1;
  return new Map(
    items.map((item) => {
      if (item.jobIndex !== undefined) return [item.id, item.jobIndex];
      while (taken.has(free)) free += 1;
      taken.add(free);
      return [item.id, free];
    }),
  );
}

/** The title of a record in the feed. */
export const recordTitle = (item: QueueItem): string =>
  item.playlistTitle?.trim() || item.displayLabel;

/** Skip reasons of Rust that mean "this result is already on disk". */
const REUSED_REASONS = new Set(["already done", "duplicate sourceContentHash"]);

const isStopped = (item: QueueItem) =>
  item.acquire.status === "cancelled" ||
  (item.acquire.status === "done" && item.transcribe.status === "cancelled");

export function createQueue(ports: QueuePorts): Queue {
  const { stages, store, log } = ports;

  /** Rows removed while their stage was still running. */
  const removed = new Map<string, QueueItem>();

  let items: readonly QueueItem[] = [];
  let load: QueueSnapshot["load"] = { status: "loading", error: null };
  /** Item id → effects in progress on it. */
  const busy = new Map<string, number>();
  /** Item id → a repeat of Brief, and whether its cancellation was asked. */
  const briefs = new Map<string, { cancelled: boolean }>();
  let run: Run | null = null;
  const listeners = new Set<() => void>();
  let snapshot: QueueSnapshot = takeSnapshot();

  function takeSnapshot(): QueueSnapshot {
    return {
      items,
      load,
      running: run !== null,
      busyItemIds: new Set(busy.keys()),
      briefItemIds: new Set(briefs.keys()),
      runItemIds: new Set(run?.members.keys()),
    };
  }

  let saveTimer: ReturnType<typeof setTimeout> | undefined;
  let savedItems: readonly QueueItem[] | null = null;
  /** Only the newest read may apply its result. */
  let loadSeq = 0;

  function emit() {
    snapshot = takeSnapshot();
    scheduleSave();
    for (const listener of listeners) listener();
  }

  /** Debounced write of the whole queue; never before the load is ready (I12). */
  function scheduleSave() {
    if (load.status !== "ready" || items === savedItems) return;
    savedItems = items;
    clearTimeout(saveTimer);
    saveTimer = setTimeout(() => {
      store.save(items).catch((e) => log({ kind: "saveFailed", error: message(e) }));
    }, 400);
  }

  const find = (id: string) => items.find((it) => it.id === id);

  /** Rows are never mutated: a change replaces the row (I1). */
  function update(id: string, change: (item: QueueItem) => QueueItem) {
    if (!find(id)) return;
    items = items.map((it) => (it.id === id ? change(it) : it));
    emit();
  }

  function setScenario(scenario: Scenario, applies: (item: QueueItem) => boolean) {
    // A row of the running run keeps what was asked about when it started.
    const changes = (it: QueueItem) =>
      !run?.members.has(it.id) && applies(it) && it.scenario !== scenario;
    if (!items.some(changes)) return;
    items = items.map((it) => (changes(it) ? { ...it, scenario } : it));
    emit();
  }

  function setBusy(id: string, isBusy: boolean) {
    const count = (busy.get(id) ?? 0) + (isBusy ? 1 : -1);
    if (count > 0) busy.set(id, count);
    else busy.delete(id);
    emit();
  }

  /** Delete whatever a row holds. Every failure goes to the log; false if any. */
  async function releaseFiles(item: QueueItem, holding = holdingOf(item)): Promise<boolean> {
    if (!holding) return true;
    let released = true;
    const attempt = async (effect: () => Promise<void>) => {
      try {
        await effect();
      } catch (e) {
        released = false;
        log({ kind: "releaseError", message: message(e), label: item.displayLabel });
      }
    };
    if ("browser" in holding) await attempt(() => stages.releaseSlot(item.id));
    await attempt(() => stages.release(item.id, holding));
    return released;
  }

  function cancelBrief(itemId: string) {
    const brief = briefs.get(itemId);
    if (!brief) return;
    brief.cancelled = true;
    const effect = stages.cancel(itemId, "brief");
    if (run) track(host, run, effect);
    else void effect.catch(() => {});
  }

  function stop(scope: "downloads" | "transcription" | "all") {
    if (scope === "all") for (const id of briefs.keys()) cancelBrief(id);
    const current = run;
    if (!current) return;
    const downloads = scope !== "transcription";
    const transcription = scope !== "downloads";
    if (downloads) current.stopDownloads = true;
    if (transcription) current.stopTranscription = true;

    const cancel = (id: string, cancelScope: "acquire" | "transcribe" | "item") => {
      setBusy(id, true);
      track(
        host,
        current,
        stages.cancel(id, cancelScope).finally(() => setBusy(id, false)),
      );
    };
    if (scope === "all") {
      for (const id of new Set([...current.acquiring, ...current.transcribing])) cancel(id, "item");
    } else if (downloads) {
      for (const id of current.acquiring) cancel(id, "acquire");
    } else {
      for (const id of current.transcribing) cancel(id, "transcribe");
    }

    for (const item of items) {
      if (!current.members.has(item.id)) continue;
      const { acquire, transcribe } = item;
      if (downloads && (acquire.status === "pending" || acquire.status === "waiting")) {
        update(item.id, (it) => ({
          ...it,
          acquire: { ...it.acquire, status: "cancelled", detail: "Cancelled" },
        }));
      } else if (transcription && acquire.status === "done" && transcribe.status === "pending") {
        current.paused.add(item.id);
        update(item.id, (it) => ({
          ...it,
          transcribe: { ...it.transcribe, status: "cancelled", detail: "Cancelled" },
        }));
        if (item.browserPrepared) releaseSlot(host, current, item);
      }
    }
    pump(host, current);
  }

  /** Stop these rows; the others of the run go on. Nothing new starts until all
   * of them are stopped. */
  function stopItems(ids: readonly string[], keepSlots = false) {
    for (const id of ids) cancelBrief(id);
    const current = run;
    if (!current) return;
    for (const itemId of ids) {
      const item = find(itemId);
      if (!item || !current.members.has(itemId)) continue;
      current.stopped.add(itemId);
      if (current.acquiring.has(itemId) || current.transcribing.has(itemId)) {
        setBusy(itemId, true);
        track(
          host,
          current,
          stages.cancel(itemId, "item").finally(() => setBusy(itemId, false)),
        );
      } else if (item.acquire.status === "pending" || item.acquire.status === "waiting") {
        update(itemId, (it) => ({
          ...it,
          acquire: { ...it.acquire, status: "cancelled", detail: "Cancelled" },
        }));
      } else if (item.acquire.status === "done" && item.transcribe.status === "pending") {
        current.paused.add(itemId);
        update(itemId, (it) => ({
          ...it,
          transcribe: { ...it.transcribe, status: "cancelled", detail: "Cancelled" },
        }));
        if (item.browserPrepared && !keepSlots) releaseSlot(host, current, item);
      }
    }
    pump(host, current);
  }

  /** Take several rows out at once. Result files stay; returns the rows that
   * could not be freed and stay in the list. */
  async function removeMany(ids: readonly string[]): Promise<string[]> {
    // A row that is leaving frees its slot with its files, here.
    stopItems(ids, true);
    const current = run;
    const gone = new Set<string>();
    const kept: string[] = [];
    for (const item of items.filter((it) => ids.includes(it.id))) {
      if (current && (current.acquiring.has(item.id) || current.transcribing.has(item.id))) {
        // The stage still uses the files: they are freed when it answers.
        removed.set(item.id, item);
        gone.add(item.id);
        continue;
      }
      // A release still in progress on it does not keep it in the list.
      current?.paused.delete(item.id);
      if (item.transcribe.status === "done" || !holdingOf(item)) {
        gone.add(item.id);
        continue;
      }
      setBusy(item.id, true);
      const released = await releaseFiles(item);
      setBusy(item.id, false);
      if (released) gone.add(item.id);
      else kept.push(item.id);
    }
    items = items.filter((it) => !gone.has(it.id));
    emit();
    if (current) pump(host, current);
    return kept;
  }

  async function retry(itemId: string, stage: "acquire" | "transcribe"): Promise<Outcome> {
    if (run) return refused("running");
    if (busy.has(itemId)) return refused("busy");
    const item = find(itemId);
    if (!item || item.acquire.status === "unsupported") return refused("notAllowed");

    // With files only the transcription is repeated, browser audio included.
    if (stage === "transcribe" && holdingOf(item)) {
      update(itemId, ({ summaryIssue: _s, ...it }) => ({
        ...it,
        transcriptPath: null,
        transcribe: { status: "pending", attempts: it.transcribe.attempts },
        subtasks: it.subtasks?.map((s) => ({ ...s, status: "pending", reason: undefined })),
      }));
      return done;
    }

    setBusy(itemId, true);
    const released = await releaseFiles(item);
    setBusy(itemId, false);
    if (!released) return refused("releaseFailed");
    // The row may have been removed while its files were being released.
    if (!find(itemId)) return refused("notAllowed");
    update(itemId, ({ artifact: _a, browserPrepared: _b, summaryIssue: _s, ...it }) => ({
      ...it,
      transcriptPath: null,
      briefVideo: null,
      reasons: undefined,
      acquire: { status: "pending", attempts: 0 },
      transcribe: { status: "pending", attempts: it.transcribe.attempts },
    }));
    return done;
  }

  function discard(itemId: string) {
    items = items.filter((it) => it.id !== itemId);
    emit();
  }

  async function remove(itemId: string): Promise<Outcome> {
    const item = find(itemId);
    if (!item) return refused("notAllowed");
    cancelBrief(itemId);
    const current = run;
    if (current && (current.acquiring.has(itemId) || current.transcribing.has(itemId))) {
      // The stage still uses the files: cancel now, free them when it answers.
      removed.set(itemId, item);
      const effect = stages.cancel(itemId, "item");
      track(host, current, effect);
      discard(itemId);
      return done;
    }
    if (busy.has(itemId)) return refused("busy");
    current?.paused.delete(itemId);
    setBusy(itemId, true);
    const released = item.transcribe.status === "done" || (await releaseFiles(item));
    setBusy(itemId, false);
    if (!released) return refused("releaseFailed");
    discard(itemId);
    if (current) pump(host, current);
    return done;
  }

  function resume(itemId: string): Outcome {
    if (run) return refused("running");
    if (busy.has(itemId)) return refused("busy");
    const item = find(itemId);
    if (!item || !isStopped(item)) return refused("notAllowed");
    const holds = holdingOf(item) !== null;
    update(itemId, (it) => ({
      ...it,
      acquire:
        it.acquire.status === "done" && holds
          ? it.acquire
          : { status: "pending", attempts: it.acquire.attempts },
      transcribe: { status: "pending", attempts: it.transcribe.attempts },
      subtasks: it.subtasks?.map((s) =>
        s.status === "done" || s.status === "skipped" ? s : { ...s, status: "pending" },
      ),
    }));
    return done;
  }

  function redo(itemId: string, language?: string | null): Outcome {
    if (run) return refused("running");
    if (busy.has(itemId) || briefs.has(itemId)) return refused("busy");
    if (find(itemId)?.transcribe.status !== "done") return refused("notAllowed");
    update(itemId, ({ reused: _r, artifact: _a, browserPrepared: _b, summaryIssue: _s, detectedLanguage: _d, ...it }) => ({
      ...it,
      ...(language !== undefined && { language }),
      noSpeech: undefined,
      madeBy: undefined,
      madeByHost: undefined,
      redo: true,
      transcriptPath: null,
      briefVideo: null,
      reasons: undefined,
      subtasks: undefined,
      acquire: { status: "pending", attempts: 0 },
      transcribe: { status: "pending", attempts: 0 },
    }));
    return done;
  }

  async function retryBrief(itemId: string, settings: AppSettings): Promise<Outcome> {
    const item = find(itemId);
    if (!item?.transcriptPath) return refused("notAllowed");
    if (briefs.has(itemId)) return refused("busy");
    const label = item.displayLabel;
    if (!briefServiceReady(settings)) {
      update(itemId, (it) => ({ ...it, summaryIssue: "summaryNotConfigured" }));
      log({ kind: "summaryNotConfigured", label });
      return refused("summaryNotConfigured");
    }
    update(itemId, ({ summaryIssue: _s, ...it }) => it);
    const brief = { cancelled: false };
    briefs.set(itemId, brief);
    emit();
    log({ kind: "briefStarted", label });
    try {
      const path = await stages.brief(
        jobRef(item, jobIndexes(items).get(itemId)!),
        item.transcriptPath,
        item.briefVideo ?? item.artifact?.videoForBrief ?? null,
        settings,
      );
      log({ kind: "briefSaved", label, path });
    } catch (e) {
      log(
        brief.cancelled
          ? { kind: "briefCancelled", label }
          : { kind: "briefFailed", label, message: message(e) },
      );
      if (!brief.cancelled) {
        const summaryReason = summaryReasonOf(message(e));
        update(itemId, (it) => ({ ...it, summaryIssue: "summaryFailed", summaryReason }));
      }
    } finally {
      briefs.delete(itemId);
      emit();
    }
    return done;
  }

  async function makeSummary(itemId: string, settings: AppSettings): Promise<Outcome> {
    const item = find(itemId);
    if (item?.transcribe.status !== "done" || !item.transcriptPath) return refused("notAllowed");
    update(itemId, (it) => ({ ...it, scenario: "summary" }));
    return retryBrief(itemId, settings);
  }

  const host: Host = {
    ports,
    items: () => items,
    find,
    update,
    setBusy,
    brief: retryBrief,
    removed: (id) => removed.get(id),
    async drop(item, holding) {
      await releaseFiles(item, holding);
      removed.delete(item.id);
    },
    ended(finished) {
      if (run !== finished) return;
      run = null;
      emit();
      finished.finish();
    },
  };

  return {
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    getSnapshot: () => snapshot,

    async load() {
      // A ready queue is newer than the stored one: reading again would undo it.
      if (load.status === "ready") return;
      const seq = ++loadSeq;
      load = { status: "loading", error: load.status === "failed" ? load.error : null };
      emit();
      const result = await store.load().catch(
        (e): StoreLoad => ({ status: "failed", error: message(e) }),
      );
      if (seq !== loadSeq) return;
      if (result.status === "failed") {
        load = { status: "failed", error: result.error };
        log({ kind: "loadFailed", error: result.error });
        emit();
        return;
      }
      if (result.status === "loaded" && result.items.length > 0) {
        const restored = result.items.map((it) => restore(it, result.disk[it.id]));
        const ids = new Set(restored.map((it) => it.id));
        items = [...restored, ...items.filter((it) => !ids.has(it.id))];
        log({ kind: "restored", count: restored.length });
      }
      load = { status: "ready", error: null };
      emit();
      if (result.status === "loaded" && result.unreadRows > 0) {
        log({ kind: "unreadRows", count: result.unreadRows });
      }
    },

    add(sources, language, scenario = "text", group) {
      const finished = new Map(
        items.filter((it) => it.transcribe.status === "done").map((it) => [it.source, it.id]),
      );
      const existing = [...new Set(sources.flatMap((s) => finished.get(s.source) ?? []))];
      const createdAt = Date.now();
      const fresh = sources.filter((source) => !finished.has(source.source));
      const shared =
        group && fresh.length > 1
          ? { groupId: ports.newId(), ...(group.title && { groupTitle: group.title }) }
          : undefined;
      const rows = fresh
        .map((source): QueueItem => {
          const unsupported = source.kind === "url" && isUnsupportedMediaUrl(source.source);
          return {
            ...source,
            id: ports.newId(),
            createdAt,
            language,
            scenario: (shared && group?.scenario) || scenario,
            ...shared,
            acquire: unsupported ? stage("unsupported", "Unsupported") : stage("pending"),
            transcribe: unsupported ? stage("cancelled", "Cancelled") : stage("pending"),
          };
        });
      if (rows.length > 0) {
        items = [...items, ...rows];
        emit();
      }
      return { added: rows.map((it) => it.id), existing };
    },
    remove,
    resume,
    redo,

    applyDefaultScenario(scenario) {
      setScenario(scenario, (it) => !it.scenario && it.transcribe.status !== "done");
    },
    setScenarioForPending(scenario) {
      setScenario(
        scenario,
        (it) => it.acquire.status === "pending" && it.transcribe.status === "pending",
      );
    },

    setScenario(ids, scenario) {
      setScenario(scenario, (it) => ids.includes(it.id) && it.transcribe.status !== "done");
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

    async start(settings, { canDownloadUrls, only }) {
      if (load.status === "loading") return refused("notLoaded");
      if (run) return refused("running");
      if (busy.size > 0) return refused("busy");
      if (!settings.outputDir?.trim()) return refused("notAllowed");
      // Said before anything starts; a link without yt-dlp is not taken at all.
      for (const item of items) {
        if ((only && !only.includes(item.id)) || !hasPendingWork(item)) continue;
        for (const code of missingFor(item, settings, { ytDlpAvailable: canDownloadUrls })) {
          log({ kind: "missing", code, label: item.displayLabel });
        }
      }
      const indexes = jobIndexes(items);
      const runnable = items
        .map((item) => ({ item, jobIndex: indexes.get(item.id)! }))
        .filter(
          ({ item }) =>
            (!only || only.includes(item.id)) &&
            (canDownloadUrls || item.kind !== "url" || item.acquire.status === "done"),
        );
      if (!runnable.some(({ item }) => hasPendingWork(item))) return refused("nothingToRun");

      const ended = new Promise<void>((finish) => {
        run = {
          settings,
          members: new Map(runnable.map(({ item, jobIndex }) => [item.id, jobIndex])),
          stopDownloads: false,
          stopTranscription: false,
          stopped: new Set(),
          acquiring: new Set(),
          transcribing: new Set(),
          paused: new Set(),
          effects: new Set(),
          finish,
        };
      });
      emit();
      pump(host, run!);
      await ended;
      return done;
    },
    stop,
    stopItem: (itemId) => stopItems([itemId]),
    stopItems,
    removeMany,
    retry,
    cancelBrief,

    retryBrief,
    makeSummary,

    clearDone() {
      items = items.filter((it) => it.transcribe.status !== "done");
      emit();
    },

    async clearAll(confirmation) {
      if (!confirmation?.confirmed) return refused("notConfirmed");
      if (run) return refused("running");
      if (busy.size > 0) return refused("busy");
      // Only what was there on the call: rows may be added meanwhile.
      const cleared = items;
      for (const item of cleared) setBusy(item.id, true);
      for (const item of cleared) {
        if (item.transcribe.status !== "done") await releaseFiles(item);
      }
      const ids = new Set(cleared.map((it) => it.id));
      items = items.filter((it) => !ids.has(it.id));
      for (const id of ids) setBusy(id, false);
      emit();
      return done;
    },

    applyBackendEvent(event) {
      if (event.type === "noSpeech") {
        update(event.jobId, (it) =>
          it.transcribe.status === "done" ? { ...it, noSpeech: true } : it,
        );
        return;
      }
      if (event.type === "summaryFailed") {
        const summaryReason = summaryReasonOf(event.detail ?? "");
        update(event.jobId, (it) => ({ ...it, summaryIssue: "summaryFailed", summaryReason }));
        return;
      }
      if (event.type === "playlistResolved") {
        if (event.subtasks.length === 0) return;
        update(event.jobId, (it) => ({
          ...it,
          playlistTitle: event.playlistTitle ?? undefined,
          subtasks: event.subtasks.map((s) => ({ ...s, status: "pending" })),
        }));
        return;
      }
      if (event.type === "settingNotApplied") {
        const { field, reasonCode } = event;
        update(event.jobId, (it) => ({
          ...it,
          // One entry per field: a repeated attempt replaces the earlier one.
          reasons: [...(it.reasons ?? []).filter((r) => r.field !== field), { field, reasonCode }],
        }));
        return;
      }
      const reused = event.status === "skipped" && REUSED_REASONS.has(event.reason ?? "");
      update(event.jobId, (it) => ({
        ...it,
        ...(reused && { reused: true }),
        subtasks: it.subtasks?.map((s) =>
          s.index === event.subtaskIndex
            ? { ...s, status: event.status, reason: event.reason ?? undefined }
            : s,
        ),
      }));
    },
  };
}
