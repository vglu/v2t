/** The restore rules, moved one to one from `queue_persist.rs::sanitize_item`. */
import type { QueueItem, StageState } from "../../types/queue";
import type { DiskFacts } from "./types";

/** A stage left mid-run belongs to a process that is gone. */
function demote(stage: StageState): StageState {
  const due = stage.status === "waiting" && (stage.nextAttemptAt ?? 0) <= Date.now();
  if (stage.status !== "running" && !due) return stage;
  const { nextAttemptAt: _, ...rest } = stage;
  return { ...rest, status: "pending" };
}

function withStatus(stage: StageState, status: StageState["status"]): StageState {
  const { detail: _d, failureKind: _f, nextAttemptAt: _n, ...rest } = stage;
  return { ...rest, status };
}

export function restore(saved: QueueItem, disk: DiskFacts | undefined): QueueItem {
  const item: QueueItem = {
    ...saved,
    acquire: demote(saved.acquire),
    transcribe: demote(saved.transcribe),
  };
  // Rows saved before scenarios existed: a finished one asked for the text, an
  // unfinished one waits for the settings (`Queue.applyDefaultScenario`).
  if (!item.scenario && item.transcribe.status === "done") item.scenario = "text";
  if (item.subtasks) {
    item.subtasks = item.subtasks.map((s) =>
      s.status === "running" ? { ...s, status: "pending" } : s,
    );
  }

  const finished = item.transcribe.status === "done";
  // Older builds saved a finished item with `acquire` demoted.
  if (finished && ["pending", "waiting", "cancelled", "error"].includes(item.acquire.status)) {
    item.acquire = withStatus(item.acquire, "done");
  }
  if (item.acquire.status !== "done") return item;

  const hasArtifact = disk?.artifact === "present";
  const hasBrowser = disk?.browser === "present";
  if (finished) {
    // A finished row holds nothing (I5); only the Brief video may outlive it.
    if (disk?.briefVideoOutsideWorkDir && item.artifact?.videoForBrief) {
      item.briefVideo = item.artifact.videoForBrief;
    }
    delete item.artifact;
    delete item.browserPrepared;
    return item;
  }
  if (!hasArtifact) delete item.artifact;
  if (!hasBrowser) delete item.browserPrepared;
  // Nothing to transcribe: download again. A stopped or failed transcription
  // keeps its status (Requeued); a waiting one is reset with the download.
  if (!hasArtifact && !hasBrowser) {
    item.acquire = withStatus(item.acquire, "pending");
    if (item.transcribe.status === "waiting") {
      item.transcribe = { ...item.transcribe, status: "pending" };
    }
  }
  return item;
}
