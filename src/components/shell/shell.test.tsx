/** Card 95: the shell and the feed of records. */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { QueueItem, StageStatus } from "../../types/queue";
import { defaultAppSettings } from "../../types/settings";
import { QueuePanel } from "../QueuePanel";

const settings = { ...defaultAppSettings, outputDir: "C:\\Out" };
let invoked: Array<{ cmd: string; args: unknown }> = [];
let stored: QueueItem[] = [];

const record = (id: string, acquire: StageStatus, transcribe: StageStatus): QueueItem => ({
  id,
  kind: "url",
  source: `https://example.com/${id}`,
  displayLabel: id,
  language: null,
  acquire: { status: acquire, attempts: 1 },
  transcribe: { status: transcribe, attempts: 1 },
  ...(transcribe === "done" && { transcriptPath: `C:\\Out\\${id}.txt` }),
});

const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 30)));
// A plain list beside the screen, a dialog while it is the sheet of a narrow window (card 107).
const feed = () =>
  screen.getByRole(document.querySelector("#record-feed[role=dialog]") ? "dialog" : "complementary", {
    name: "Records",
  });
const feedItem = (name: RegExp) => within(feed()).getByRole("button", { name });
const title = () => screen.getByTestId("record-title");

beforeEach(() => {
  invoked = [];
  stored = [
    record("first", "done", "done"),
    record("second", "cancelled", "pending"),
    record("third", "error", "pending"),
  ];
  mockWindows("main");
  mockIPC((cmd, args) => {
    invoked.push({ cmd, args });
    if (cmd === "load_ui_queue_state") return { items: stored, disk: {} };
    if (cmd === "acquire_media_item") return new Promise(() => {});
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

describe("the feed: link or file (owner decision № 43)", () => {
  it("marks each row as a link or a file, with a name a screen reader can say", async () => {
    stored = [
      record("web", "done", "done"),
      { ...record("disk", "done", "done"), kind: "file", source: "C:\\Videos\\disk.mp4" },
    ];
    await open();
    const rows = within(feed()).getAllByTestId("queue-row");
    expect(within(rows[0]).getByTestId("feed-kind")).toHaveTextContent("Link");
    expect(within(rows[1]).getByTestId("feed-kind")).toHaveTextContent("File");
    // The glyph itself is decoration; the name comes from the text.
    expect(within(rows[0]).getByTestId("feed-kind").querySelector("[aria-hidden=true]")).not.toBeNull();
  });
});

describe("the feed", () => {
  it("lists every stored record with its state and opens the chosen one", async () => {
    await open();

    expect(within(feed()).getAllByTestId("queue-row")).toHaveLength(3);
    expect(feedItem(/second/)).toHaveTextContent("stopped");
    expect(feedItem(/third/)).toHaveTextContent("error");
    // The add screen until a record is chosen.
    expect(screen.queryByTestId("record-title")).toBeNull();
    fireEvent.click(feedItem(/first/));
    expect(title()).toHaveTextContent("first");

    fireEvent.click(feedItem(/third/));
    expect(title()).toHaveTextContent("third");
    expect(feedItem(/third/)).toHaveAttribute("aria-current", "true");
  });

  it("moves between records with the arrows", async () => {
    await open();
    feedItem(/first/).focus();

    await userEvent.keyboard("{ArrowDown}");
    expect(feedItem(/second/)).toHaveFocus();
    expect(title()).toHaveTextContent("second");
    await userEvent.keyboard("{ArrowUp}");
    expect(title()).toHaveTextContent("first");
  });

  it("continues a stopped record and only that one", async () => {
    stored.push(record("fourth", "pending", "pending"));
    await open();
    fireEvent.click(feedItem(/second/));

    fireEvent.click(screen.getByRole("button", { name: "Continue" }));
    await settle();

    expect(
      invoked.filter((c) => c.cmd === "acquire_media_item").map((c) => (c.args as { jobId: string }).jobId),
    ).toEqual(["second"]);
  });

  it("removes one record", async () => {
    await open();
    fireEvent.click(feedItem(/third/));

    // Card 211: the one "Delete record…" asks first; the row goes when it is confirmed.
    fireEvent.click(screen.getByRole("button", { name: "Delete record…" }));
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Delete" }));
    await settle();

    expect(within(feed()).getAllByTestId("queue-row")).toHaveLength(2);
  });

  it("asks before clearing everything", async () => {
    await open();

    fireEvent.click(screen.getByRole("button", { name: "Actions with the list" }));
    fireEvent.click(screen.getByRole("button", { name: "Clear the whole list…" }));
    const dialog = screen.getByRole("dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await settle();
    expect(within(feed()).getAllByTestId("queue-row")).toHaveLength(3);

    fireEvent.click(screen.getByRole("button", { name: "Actions with the list" }));
    fireEvent.click(screen.getByRole("button", { name: "Clear the whole list…" }));
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Clear the list" }));
    await settle();
    expect(within(feed()).queryAllByTestId("queue-row")).toHaveLength(0);
    expect(feed()).toHaveTextContent("Nothing yet");
  });

  it("keeps one main action on the screen", async () => {
    stored.push(record("fourth", "pending", "pending"));
    await open();
    const primaries = () =>
      screen.getAllByRole("button").filter((b) => b.classList.contains("primary"));

    for (const name of [/first/, /second/, /third/, /fourth/]) {
      fireEvent.click(feedItem(name));
      expect(primaries(), String(name)).toHaveLength(1);
    }
    fireEvent.click(within(feed()).getByRole("button", { name: /New record/ }));
    expect(primaries()).toHaveLength(1);
  });

  it("shows no Start of the queue on a failed record while other records wait", async () => {
    stored.push(record("fourth", "pending", "pending"));
    await open();
    fireEvent.click(feedItem(/third/));
    await settle();

    // «Get text» would take the fourth record, not this one: only its own Retry is here (card 108).
    expect(screen.queryByTestId("start-queue")).toBeNull();
    const primaries = screen.getAllByRole("button").filter((b) => b.classList.contains("primary"));
    expect(primaries).toHaveLength(1);

    fireEvent.click(feedItem(/fourth/));
    await settle();
    expect(screen.getByTestId("start-queue")).toBeInTheDocument();
  });

  it("makes copying the text the main action of a finished record", async () => {
    stored.push(record("fourth", "pending", "pending"));
    await open();
    fireEvent.click(feedItem(/first/));

    // This backend has no text to give: the way to the file stays the main one.
    await settle();
    expect(screen.getByRole("button", { name: "Open text file" })).toHaveClass("primary");
    expect(screen.queryByTestId("start-queue")).toBeNull();

    // A record still waiting keeps the main way.
    fireEvent.click(feedItem(/fourth/));
    expect(screen.getByTestId("start-queue")).toHaveClass("primary");
  });

  it("offers one way on from a stopped record, the rest under More", async () => {
    stored.push(record("fourth", "pending", "pending"));
    await open();
    fireEvent.click(feedItem(/second/));

    expect(screen.getByRole("button", { name: "Continue" })).toHaveClass("primary");
    expect(screen.queryByTestId("start-queue")).toBeNull();
    const retry = screen.getByRole("button", { name: "Retry this video" });
    expect(retry.closest("details")).not.toBeNull();
    expect(retry.closest("details")).not.toHaveAttribute("open");
    expect(retry.closest("details")?.querySelector("summary")).toHaveTextContent("More");
  });
});

describe("the sheet of a narrow window", () => {
  it("takes the focus, closes with Escape and gives the focus back", async () => {
    await open();
    const opener = screen.getByTestId("open-records");

    await userEvent.click(opener);
    expect(opener).toHaveAttribute("aria-expanded", "true");
    expect(feed().contains(document.activeElement)).toBe(true);

    await userEvent.keyboard("{Escape}");
    expect(opener).toHaveAttribute("aria-expanded", "false");
    expect(opener).toHaveFocus();
  });
});
