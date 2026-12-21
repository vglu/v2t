/** Card 208: the feed in groups: what works now, then Today, Yesterday, Earlier. */
import { type FeedEntry } from "./jobs";
import { shownStatus } from "../components/shell/processing";

export type FeedGroupName = "active" | "today" | "yesterday" | "earlier";
export type FeedGroup = { name: FeedGroupName; entries: FeedEntry[] };

const ORDER: FeedGroupName[] = ["active", "today", "yesterday", "earlier"];

const startOfDay = (at: number) => {
  const d = new Date(at);
  d.setHours(0, 0, 0, 0);
  return d.getTime();
};

/** "today" / "yesterday" / "earlier" for a moment; a record without a time is earlier. */
export function dayOf(createdAt: number | undefined, now: number): Exclude<FeedGroupName, "active"> {
  if (!createdAt) return "earlier";
  const today = startOfDay(now);
  if (createdAt >= today) return "today";
  const yesterday = new Date(today);
  yesterday.setDate(yesterday.getDate() - 1);
  return createdAt >= yesterday.getTime() ? "yesterday" : "earlier";
}

const records = (entry: FeedEntry) => ("job" in entry ? entry.job.records : [entry.item]);

/** Whether the entry is being worked on or waits for its turn. */
const isActive = (entry: FeedEntry) =>
  records(entry).some((item) => {
    const shown = shownStatus(item);
    return shown === "running" || shown === "waiting";
  });

/** The order inside a group is the order of the list; empty groups are left out. */
export function groupFeed(entries: readonly FeedEntry[], now: number): FeedGroup[] {
  const by = new Map<FeedGroupName, FeedEntry[]>();
  for (const entry of entries) {
    const name = isActive(entry) ? "active" : dayOf(records(entry)[0]?.createdAt, now);
    const list = by.get(name);
    if (list) list.push(entry);
    else by.set(name, [entry]);
  }
  return ORDER.filter((name) => by.has(name)).map((name) => ({ name, entries: by.get(name)! }));
}
