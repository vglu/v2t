/** Card 207: one consent before the first send to a cloud service. A start of
 * several records does not ask the same thing twice; a refusal sends nothing;
 * the answer is remembered by Rust per kind and host. */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import i18n from "../i18n";
import type { QueueItem } from "../types/queue";
import { type AppSettings, defaultAppSettings } from "../types/settings";
import { QueuePanel } from "./QueuePanel";

const cloud: AppSettings = {
  ...defaultAppSettings,
  outputDir: "C:\\Out",
  transcriptionMode: "httpApi",
  apiBaseUrl: "https://api.example.com/v1",
  acquireConcurrency: 8,
  maxPendingArtifacts: 100,
};
const sound = { kind: "recognition", host: "api.example.com", local: false, parts: ["audio"] };

const record = (id: string): QueueItem => ({
  id,
  kind: "file",
  source: `D:\\media\\${id}.mp4`,
  displayLabel: id,
  language: null,
  scenario: "text",
  acquire: { status: "pending", attempts: 0 },
  transcribe: { status: "pending", attempts: 0 },
});

let stored: QueueItem[] = [];
/** What Rust answers: the sends still waiting for a yes. Emptied by a grant. */
let waiting: unknown[] = [];
let invoked: Array<{ cmd: string; args: Record<string, unknown> }> = [];

const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 30)));
const calls = (cmd: string) => invoked.filter((c) => c.cmd === cmd).map((c) => c.args);
const click = async (el: Element) => {
  fireEvent.click(el);
  await settle();
};
const dialogs = () => screen.queryAllByRole("dialog");

beforeEach(() => {
  invoked = [];
  waiting = [sound];
  stored = [record("one"), record("two"), record("three")];
  localStorage.clear();
  mockWindows("main");
  mockIPC((cmd, args) => {
    invoked.push({ cmd, args: (args ?? {}) as Record<string, unknown> });
    if (cmd === "load_ui_queue_state") return { items: stored, disk: {} };
    if (cmd === "acquire_media_item") return new Promise(() => {});
    if (cmd === "pending_sends") return waiting;
    if (cmd === "grant_send_consent") waiting = [];
    return null;
  });
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  await i18n.changeLanguage("en");
});

async function start() {
  render(<QueuePanel settings={cloud} readinessComplete={true} />);
  await settle();
  await click(screen.getByTestId("start-queue"));
}

describe("one consent before the first send", () => {
  it("a batch whose send has no consent yet asks once, in the consent window", async () => {
    await start();

    expect(dialogs()).toHaveLength(1);
    const dialog = dialogs()[0]!;
    expect(dialog).toHaveTextContent("api.example.com");
    expect(within(dialog).getByRole("button", { name: "Allow" })).toBeTruthy();
    expect(within(dialog).queryByRole("button", { name: /^Send 3/ })).toBeNull();
    expect(calls("acquire_media_item")).toHaveLength(0);

    await click(within(dialog).getByRole("button", { name: "Allow" }));

    expect(dialogs()).toHaveLength(0);
    expect(calls("grant_send_consent")).toEqual([{ kind: "recognition", host: "api.example.com" }]);
    expect(calls("acquire_media_item")).toHaveLength(3);
  });

  it("refusing sends nothing and records nothing", async () => {
    await start();

    await click(screen.getByRole("button", { name: "Don't send" }));

    expect(dialogs()).toHaveLength(0);
    expect(calls("grant_send_consent")).toEqual([]);
    expect(calls("acquire_media_item")).toHaveLength(0);
  });

  it("closing the window with the cross is a refusal too", async () => {
    await start();

    await click(within(dialogs()[0]!).getByRole("button", { name: "Close" }));

    expect(calls("grant_send_consent")).toEqual([]);
    expect(calls("acquire_media_item")).toHaveLength(0);
  });

  it("once allowed, a later start does not ask the same thing again", async () => {
    stored = [record("one")];
    await start();
    await click(screen.getByRole("button", { name: "Allow" }));
    expect(calls("acquire_media_item")).toHaveLength(1);
    const asked = calls("grant_send_consent").length;

    // Rust now has the consent: nothing waits for it.
    expect(waiting).toEqual([]);
    cleanup();
    invoked = [];
    stored = [record("two")];
    await start();

    expect(dialogs()).toHaveLength(0);
    expect(calls("grant_send_consent")).toEqual([]);
    expect(asked).toBe(1);
    expect(calls("acquire_media_item")).toHaveLength(1);
  });

  it("a new recipient is asked about again", async () => {
    stored = [record("one")];
    await start();
    await click(screen.getByRole("button", { name: "Allow" }));
    cleanup();
    invoked = [];
    waiting = [{ ...sound, host: "other.example.com" }];
    stored = [record("two")];
    await start();

    expect(dialogs()).toHaveLength(1);
    expect(dialogs()[0]).toHaveTextContent("other.example.com");
    expect(calls("acquire_media_item")).toHaveLength(0);
  });

  it("with the consent already given, a batch still confirms its size (not a second consent)", async () => {
    waiting = [];
    await start();

    expect(dialogs()).toHaveLength(1);
    expect(dialogs()[0]).toHaveTextContent("3 records");
    expect(calls("grant_send_consent")).toEqual([]);
  });
});
