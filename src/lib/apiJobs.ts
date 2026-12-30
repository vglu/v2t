/** Card 220: the jobs of the REST API, shown as records of the list. They belong
 * to Rust: the window never stores, starts or retries them. */
import { useEffect, useMemo, useState } from "react";
import { itemStatus, type JobProgressSnapshot, type QueueItem, type StageState } from "../types/queue";
import { folderName } from "./jobs";
import { shortLabel } from "./queueUtils";

/** `ApiJobView` of `api_job_registry.rs`. */
export type ApiJobView = {
  id: string;
  status: "queued" | "running" | "done" | "failed" | "cancelled" | "interrupted";
  createdAt: string;
  updatedAt: string;
  source: string;
  sourceKind: string;
  displayLabel: string;
  progress?: JobProgressSnapshot;
  transcriptPath?: string;
  error?: string;
  batchId?: string;
  reasons?: Array<{ field: string; reasonCode: string }>;
};

/** Phases of getting the sound; `download` is what the job fetches before it runs. */
export const DOWNLOAD_PHASES = new Set([
  "download",
  "yt-dlp",
  "yt-dlp-video",
  "ffmpeg",
  "audio-save",
  "prepare",
]);

export type ApiEntry = {
  view: ApiJobView;
  item: QueueItem;
};

const stage = (status: StageState["status"], detail?: string): StageState => ({
  status,
  attempts: status === "pending" ? 0 : 1,
  ...(detail && { detail }),
});

function stages(view: ApiJobView): { acquire: StageState; transcribe: StageState } {
  // Where the job was when it got there.
  const phase = view.progress?.phase;
  const fetching = !phase || DOWNLOAD_PHASES.has(phase);
  const at = (state: StageState) =>
    fetching
      ? { acquire: state, transcribe: stage("pending") }
      : { acquire: stage("done"), transcribe: state };
  switch (view.status) {
    case "queued":
      return { acquire: stage("waiting"), transcribe: stage("pending") };
    case "running":
      return at(stage("running"));
    case "done":
      return { acquire: stage("done"), transcribe: stage("done") };
    case "cancelled":
      return at(stage("cancelled"));
    case "failed":
      return at(stage("error", view.error));
    case "interrupted":
      return at(stage("error", view.error ?? "Interrupted: the app was closed during the job"));
  }
}

function labelOf(view: ApiJobView): string {
  const given = view.displayLabel?.trim();
  if (given && given !== view.source) return given;
  if (view.sourceKind === "url") return shortLabel(view.source);
  return folderName(view.source)?.replace(/\.[^.]+$/, "") || view.source;
}

/** A job of the API that is still going; deleting its record cancels it. */
export const isActiveApiItem = (item: QueueItem) =>
  item.api === true && ["running", "waiting"].includes(itemStatus(item));

export function apiItem(view: ApiJobView): QueueItem {
  return {
    id: view.id,
    api: true,
    kind: view.sourceKind === "url" ? "url" : "file",
    source: view.source,
    displayLabel: labelOf(view),
    ...(view.batchId && { groupId: view.batchId }),
    createdAt: Date.parse(view.createdAt),
    language: null,
    scenario: "text",
    ...stages(view),
    ...(view.status === "done" && { transcriptPath: view.transcriptPath }),
    ...(view.reasons && { reasons: view.reasons }),
  };
}

export const isActiveJob = (view: ApiJobView) =>
  view.status === "queued" || view.status === "running";

/** A snapshot may arrive after an event: the older of the two is not taken. */
const isNews = (next: ApiJobView, held: ApiJobView | undefined) =>
  !held ||
  (Date.parse(next.updatedAt) >= Date.parse(held.updatedAt) &&
    (isActiveJob(held) || !isActiveJob(next)));

/** Finished jobs the user took from the list. */
const DISMISSED = "v2t.apiDismissed";

function readDismissed(): string[] {
  try {
    const ids: unknown = JSON.parse(localStorage.getItem(DISMISSED) ?? "[]");
    return Array.isArray(ids) ? ids.filter((id) => typeof id === "string") : [];
  } catch {
    return [];
  }
}

/** How often what was told is drawn: a batch tells hundreds of changes at once. */
const DRAW_EVERY_MS = 100;

async function cancel(ids: readonly string[]) {
  const { invoke } = await import("@tauri-apps/api/core");
  await Promise.all(ids.map((jobId) => invoke("cancel_queue_job", { jobId })));
}

export function useApiJobs() {
  const [jobs, setJobs] = useState<ReadonlyMap<string, ApiEntry>>(() => new Map());
  const [dismissed, setDismissed] = useState<ReadonlySet<string>>(() => new Set(readDismissed()));

  useEffect(() => {
    let closed = false;
    let unlisten: (() => void) | undefined;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const told: ApiJobView[] = [];
    const draw = () => {
      timer = undefined;
      const batch = told.splice(0);
      setJobs((held) => {
        const next = new Map(held);
        for (const view of batch) {
          if (isNews(view, next.get(view.id)?.view)) {
            next.set(view.id, { view, item: apiItem(view) });
          }
        }
        return next;
      });
    };
    const take = (views: ApiJobView[]) => {
      if (closed) return;
      for (const view of views) told.push(view);
      timer ??= setTimeout(draw, DRAW_EVERY_MS);
    };
    void (async () => {
      const { listen } = await import("@tauri-apps/api/event");
      // Listening first: nothing is lost between the snapshot and the events.
      const release = await listen<ApiJobView>("api-job-changed", (ev) => take([ev.payload]));
      if (closed) return release();
      unlisten = release;
      const { invoke } = await import("@tauri-apps/api/core");
      const listed = await invoke<ApiJobView[] | null>("api_jobs_list");
      if (listed) take(listed);
    })().catch(() => {
      /* web / e2e without Tauri */
    });
    return () => {
      closed = true;
      clearTimeout(timer);
      unlisten?.();
    };
  }, []);

  const shown = useMemo(
    () =>
      [...jobs.values()]
        .filter((entry) => !dismissed.has(entry.view.id))
        // By the time of submission; events of a batch may come in any order.
        .sort((a, b) => a.item.createdAt! - b.item.createdAt!),
    [jobs, dismissed],
  );

  const active = (ids: readonly string[]) =>
    ids.filter((id) => {
      const view = jobs.get(id)?.view;
      return view !== undefined && isActiveJob(view);
    });

  /** Takes jobs from the list; one that is still going is cancelled. */
  const remove = (ids: readonly string[]) => {
    const known = ids.filter((id) => jobs.has(id));
    if (known.length === 0) return;
    void cancel(active(known)).catch(() => {});
    setDismissed((old) => {
      const next = new Set([...old, ...known]);
      localStorage.setItem(DISMISSED, JSON.stringify([...next]));
      return next;
    });
  };

  const stop = (ids: readonly string[]) => void cancel(active(ids)).catch(() => {});

  return {
    shown,
    remove,
    stop,
    isActive: (id: string) => active([id]).length > 0,
  };
}
