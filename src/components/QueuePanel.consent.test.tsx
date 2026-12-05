/** Card 86: Start asks before anything is sent, and names who gets what. */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { defaultAppSettings } from "../types/settings";
import { QueuePanel } from "./QueuePanel";

const settings = {
  ...defaultAppSettings,
  outputDir: "C:\\Out",
  transcriptionMode: "localWhisper" as const,
};
const withFrames = {
  kind: "summary",
  host: "one.example",
  local: false,
  parts: ["text", "frames", "title"],
};
let send = withFrames;
let invoked: Array<{ cmd: string; args: unknown }> = [];

const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 30)));
const click = async (element: HTMLElement) => {
  fireEvent.click(element);
  await settle();
};
const called = (cmd: string) => invoked.filter((c) => c.cmd === cmd);

beforeEach(() => {
  invoked = [];
  send = withFrames;
  mockWindows("main");
  mockIPC((cmd, args) => {
    invoked.push({ cmd, args });
    if (cmd === "load_ui_queue_state") return { items: [], disk: {} };
    if (cmd === "pending_sends") return [send];
    if (cmd === "acquire_media_item") return new Promise(() => {});
    return null;
  });
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

async function startOneUrl() {
  render(<QueuePanel settings={settings} readinessComplete={true} />);
  await settle();
  fireEvent.change(screen.getByTestId("url-input"), {
    target: { value: "https://example.com/video" },
  });
  await click(screen.getByTestId("add-urls"));
  await click(screen.getByTestId("start-queue"));
}

describe("consent before sending", () => {
  it("names the recipient and what goes; Cancel sends nothing", async () => {
    await startOneUrl();

    const dialog = screen.getByRole("dialog");
    expect(dialog).toHaveTextContent("one.example");
    expect(dialog).toHaveTextContent(/text of the recording/i);
    expect(dialog).toHaveTextContent(/frames from the video/i);
    expect(called("acquire_media_item")).toHaveLength(0);

    await click(screen.getByRole("button", { name: "Don't send" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(called("grant_send_consent")).toHaveLength(0);
    expect(called("acquire_media_item")).toHaveLength(0);
  });

  it("names the file name among what goes, and promises nothing next to frames", async () => {
    await startOneUrl();

    const dialog = await screen.findByRole("dialog");
    expect(dialog).toHaveTextContent("the file name will be in the title of the summary");
    expect(dialog).not.toHaveTextContent("The recording itself is not sent");
  });

  it("says the recording stays when only text goes", async () => {
    send = { ...withFrames, parts: ["text", "title"] };
    await startOneUrl();

    expect(await screen.findByRole("dialog")).toHaveTextContent("The recording itself is not sent");
  });

  it("records the consent and then starts", async () => {
    await startOneUrl();

    fireEvent.click(await screen.findByRole("button", { name: "Allow" }));

    // The grant and the runners' first import take no fixed time: wait for them.
    await waitFor(() => expect(called("acquire_media_item")).toHaveLength(1), { timeout: 5000 });
    expect(called("grant_send_consent").map((c) => c.args)).toEqual([
      { kind: "summary", host: "one.example" },
    ]);
  });
});
