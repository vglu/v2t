/** Card 208: the feed groups by date, shows name, kind and state, has "⋯" menus and a search by name. */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { QueueItem, StageStatus } from "../../types/queue";
import { defaultAppSettings } from "../../types/settings";
import { QueuePanel } from "../QueuePanel";

const settings = { ...defaultAppSettings, outputDir: "C:\\Out" };
let invoked: Array<{ cmd: string; args: unknown }> = [];
let stored: QueueItem[] = [];

const DAY = 86_400_000;
// Noon of a day before today, whatever the hour the test runs at.
const noon = (daysBack: number) => {
  const d = new Date();
  d.setDate(d.getDate() - daysBack);
  d.setHours(12, 0, 0, 0);
  return Date.now() - d.getTime();
};
const record = (
  id: string,
  acquire: StageStatus,
  transcribe: StageStatus,
  ago = 0,
  more: Partial<QueueItem> = {},
): QueueItem => ({
  id,
  kind: "url",
  source: `https://example.com/${id}`,
  displayLabel: id,
  language: null,
  acquire: { status: acquire, attempts: 1 },
  transcribe: { status: transcribe, attempts: 1 },
  createdAt: Date.now() - ago,
  ...(transcribe === "done" && { transcriptPath: `C:\\Out\\${id}.txt` }),
  ...more,
});

const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 30)));
const feed = () =>
  screen.getByRole(document.querySelector("#record-feed[role=dialog]") ? "dialog" : "complementary", {
    name: "Records",
  });
const rows = () => within(feed()).getAllByTestId("queue-row");

beforeEach(() => {
  invoked = [];
  stored = [
    record("alpha", "done", "done", 0),
    record("beta", "done", "done", noon(1), { kind: "file", source: "C:\\V\\beta.mp4" }),
    record("gamma", "done", "done", noon(5)),
    {
      ...record("delta", "waiting", "pending", noon(4)),
      // Still to wait for its turn after the restore.
      acquire: { status: "waiting", attempts: 1, nextAttemptAt: Date.now() + DAY },
    },
    record("omega", "done", "done", 0, { scenario: "summary" }),
  ];
  mockWindows("main");
  mockIPC((cmd, args) => {
    invoked.push({ cmd, args });
    if (cmd === "load_ui_queue_state") return { items: stored, disk: {} };
    if (cmd === "open_record_for_item") return null;
    return null;
  });
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

async function open() {
  render(<QueuePanel settings={settings} readinessComplete={true} />);
  await settle();
}

describe("grouping by date", () => {
  it("puts the working record first under 'In progress', then Today, Yesterday, Earlier", async () => {
    await open();
    const headings = within(feed())
      .getAllByRole("heading", { level: 3 })
      .map((h) => h.textContent);
    expect(headings).toEqual(["In progress", "Today", "Yesterday", "Earlier"]);
    const names = rows().map((r) => r.querySelector("[data-record]")!.getAttribute("data-record"));
    expect(names[0]).toBe("delta");
    expect(names.slice(1, 3).sort()).toEqual(["alpha", "omega"]);
    expect(names[3]).toBe("beta");
    expect(names[4]).toBe("gamma");
  });
});

describe("the row", () => {
  it("shows name, kind of source and 'State · when'", async () => {
    await open();
    const alpha = rows().find((r) => within(r).queryByText("alpha"))!;
    expect(within(alpha).getByTestId("feed-kind")).toHaveTextContent("Link");
    expect(within(alpha).getByTestId("feed-meta")).toHaveTextContent(/done\s*·\s*today/i);
    const beta = rows().find((r) => within(r).queryByText("beta"))!;
    expect(within(beta).getByTestId("feed-kind")).toHaveTextContent("File");
    expect(within(beta).getByTestId("feed-meta")).toHaveTextContent(/done\s*·\s*yesterday/i);
  });

  it("marks a record that has a summary", async () => {
    await open();
    const omega = rows().find((r) => within(r).queryByText("omega"))!;
    expect(within(omega).getByText("Summary")).toBeInTheDocument();
    const alpha = rows().find((r) => within(r).queryByText("alpha"))!;
    expect(within(alpha).queryByText("Summary")).toBeNull();
  });
});

describe('the "⋯" menus', () => {
  it("a row has Open folder and the one Delete…, which asks in the common dialog", async () => {
    await open();
    const alpha = rows().find((r) => within(r).queryByText("alpha"))!;
    fireEvent.click(within(alpha).getByRole("button", { name: "Actions for this record" }));
    expect(screen.getByRole("button", { name: "Open folder" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Delete…" }));
    await settle();
    const dialog = screen.getByRole("dialog", { name: "Delete this record?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Delete" }));
    await settle();
    expect(within(feed()).queryByText("alpha")).toBeNull();
  });

  it("the head has the mass actions; they are not at the foot of the feed any more", async () => {
    await open();
    expect(screen.queryByRole("button", { name: /^Remove (done|all)/ })).toBeNull();
    expect(screen.queryByRole("button", { name: "Clear finished" })).toBeNull();
    fireEvent.click(within(feed()).getByRole("button", { name: "Actions with the list" }));
    expect(screen.getByRole("button", { name: "Clear finished" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Clear the whole list…" }));
    const dialog = screen.getByRole("dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Clear the list" }));
    await settle();
    expect(screen.queryAllByTestId("queue-row")).toHaveLength(0);
  });
});

describe("search by name", () => {
  const field = () => within(feed()).getByRole("searchbox", { name: "Search by name" });

  it("filters by the name only and says when nothing is found", async () => {
    await open();
    fireEvent.change(field(), { target: { value: "ALP" } });
    expect(rows()).toHaveLength(1);
    // The source is not the name: "example.com" is in every source.
    fireEvent.change(field(), { target: { value: "example.com" } });
    expect(within(feed()).queryAllByTestId("queue-row")).toHaveLength(0);
    expect(within(feed()).getByRole("status")).toHaveTextContent("Nothing found for this name.");
    fireEvent.change(field(), { target: { value: "" } });
    expect(rows()).toHaveLength(5);
  });

  it("the drop hint shows only while the feed is empty", async () => {
    await open();
    expect(within(feed()).queryByText(/Drop files and folders/)).toBeNull();
    cleanup();
    stored = [];
    await open();
    expect(within(feed()).getByText(/Drop files and folders/)).toBeInTheDocument();
  });
});
