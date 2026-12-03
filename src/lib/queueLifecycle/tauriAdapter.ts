/**
 * The production adapter of `StagePort` and `StorePort`. Reading error strings
 * and the wire forms of the commands stays here.
 */
import { StageError } from "../../types/job";
import type { QueueItem } from "../../types/queue";
import {
  acquireMediaItem,
  cancelQueueJob,
  discardArtifact,
  discardTempWorkDir,
  releaseQueueJobSlot,
  runBriefForItem,
  transcribeArtifact,
  uiQueueUnreadRows,
} from "../invokeSafe";
import { transcribeInBrowser } from "./browserTranscribe";
import type { DiskFacts, StagePort, StorePort } from "./types";

const text = (e: unknown) => (e instanceof Error ? e.message : String(e));
const isCancelled = (message: string) => message.toLowerCase().includes("cancelled");

export const tauriStages: StagePort = {
  async acquire(job, settings) {
    try {
      const outcome = await acquireMediaItem({
        jobId: job.id,
        jobIndex: job.jobIndex,
        source: job.source,
        sourceKind: job.sourceKind,
        displayLabel: job.displayLabel,
        settings,
      });
      if (outcome.kind === "ready") {
        const { kind, ...artifact } = outcome;
        return { kind, artifact };
      }
      if (outcome.kind === "browserPrepared") {
        const { kind, ...payload } = outcome;
        return { kind, payload };
      }
      return outcome;
    } catch (e) {
      const message = text(e);
      return isCancelled(message) ? { kind: "cancelled" } : { kind: "failed", message };
    }
  },

  async transcribe(job, holding, settings, stopped) {
    if ("browser" in holding) return transcribeInBrowser(job, holding.browser, settings, stopped);
    try {
      const saved = await transcribeArtifact({
        jobId: job.id,
        jobIndex: job.jobIndex,
        source: job.source,
        sourceKind: job.sourceKind,
        artifact: holding.artifact,
        settings,
      });
      return { kind: "done", ...saved };
    } catch (e) {
      const message = text(e);
      const failure = e instanceof StageError ? e.failure : null;
      const unfinished = {
        holding: failure?.artifact ?? ("kept" as const),
        ...(failure?.transcriptPath && { transcriptPath: failure.transcriptPath }),
      };
      return failure?.cancelled || isCancelled(message)
        ? { kind: "cancelled", ...unfinished }
        : { kind: "failed", message, ...unfinished };
    }
  },

  brief: (job, transcriptPath, video, settings) =>
    runBriefForItem(job.id, transcriptPath, video, settings),

  cancel: (itemId, scope) => cancelQueueJob(scope === "item" ? itemId : `${itemId}:${scope}`),

  releaseSlot: releaseQueueJobSlot,

  release: (_itemId, holding) =>
    "browser" in holding
      ? discardTempWorkDir(holding.browser.workDir)
      : discardArtifact(holding.artifact),
};

/** Outside Tauri (vite dev, e2e) there is no stored queue. */
const inTauri = () => "__TAURI_INTERNALS__" in window;

export const tauriStore: StorePort = {
  async load() {
    try {
      const { invoke } = await import("@tauri-apps/api/core");
      const state = await invoke<{ items: QueueItem[]; disk: Record<string, DiskFacts> }>(
        "load_ui_queue_state",
      );
      if (!Array.isArray(state?.items)) throw new Error("load_ui_queue_state returned no list");
      return { status: "loaded", ...state, unreadRows: await uiQueueUnreadRows() };
    } catch (e) {
      return inTauri() ? { status: "failed", error: text(e) } : { status: "unavailable" };
    }
  },

  async save(items) {
    try {
      const { invoke } = await import("@tauri-apps/api/core");
      await invoke("save_ui_queue", { items });
    } catch (e) {
      if (inTauri()) throw new Error(text(e));
    }
  },
};
