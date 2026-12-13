/** A job: what was added in one go (card 139). Records stay records; those of
 * one job carry its id and, when the job has a name, its title. */
import { itemStatus, type QueueItem } from "../types/queue";

export type Job = { id: string; title?: string; records: QueueItem[] };
export type FeedEntry = { key: string; item: QueueItem } | { key: string; job: Job };

export const jobKey = (groupId: string) => `job:${groupId}`;

/** The list as it is shown, in the order of the first record. A job of one is
 * a record. */
export function feedEntries(items: readonly QueueItem[]): FeedEntry[] {
  const groups = new Map<string, QueueItem[]>();
  for (const item of items) {
    if (!item.groupId) continue;
    const records = groups.get(item.groupId);
    if (records) records.push(item);
    else groups.set(item.groupId, [item]);
  }
  return items.flatMap((item): FeedEntry[] => {
    const id = item.groupId;
    const records = id ? groups.get(id)! : [];
    if (!id || records.length < 2) return [{ key: item.id, item }];
    if (records[0] !== item) return [];
    return [{ key: jobKey(id), job: { id, title: item.groupTitle, records } }];
  });
}

export type Tally = { total: number; done: number; failed: number; running: number };

/** The progress of the records of a job, or of the videos of a playlist. */
export function tally(records: readonly QueueItem[]): Tally {
  return count(records.map(itemStatus));
}

export function subtaskTally(item: QueueItem): Tally {
  // A video skipped as already done has its text.
  return count((item.subtasks ?? []).map((s) => (s.status === "skipped" ? "done" : s.status)));
}

function count(statuses: readonly string[]): Tally {
  const of = (status: string) => statuses.filter((s) => s === status).length;
  return { total: statuses.length, done: of("done"), failed: of("error"), running: of("running") };
}

/** A stage is still to be run, and nothing has stopped the record. */
export const hasPendingWork = (item: QueueItem) =>
  item.acquire.status === "pending" ||
  item.acquire.status === "waiting" ||
  (item.acquire.status === "done" && item.transcribe.status === "pending");

/** Whether the start of a job takes this record when it is ticked: a waiting one
 * or a stopped one. A link nothing can download is not taken. */
export function takeable(item: QueueItem, canDownload: boolean): boolean {
  if (item.kind === "url" && !canDownload && item.acquire.status !== "done") return false;
  return hasPendingWork(item) || itemStatus(item) === "cancelled";
}

/** The ids of the records that belong to a job of several. */
export const inJobs = (items: readonly QueueItem[]) =>
  new Set(
    feedEntries(items).flatMap((e) => ("job" in e ? e.job.records.map((it) => it.id) : [])),
  );

export const folderName = (path: string) =>
  path.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || undefined;
