/** Card 100: choosing the summary service and the whole consent window. */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { row, settings as base } from "../lib/queueLifecycle/testPorts";
import type { QueueItem } from "../types/queue";
import type { AppSettings } from "../types/settings";
import { QueuePanel } from "./QueuePanel";
import { SendConsents } from "./SendConsents";

const KEY = "sk-made-up-secret-100";
const GOOGLE = "generativelanguage.googleapis.com";
const toSummary = {
  kind: "summary",
  host: GOOGLE,
  local: false,
  parts: ["text", "frames", "title"],
};

const noService: AppSettings = {
  ...base,
  transcriptionMode: "localWhisper",
  briefProvider: "none",
  geminiApiKey: "",
};
const ready: AppSettings = { ...noService, briefProvider: "gemini", geminiApiKey: "made-up" };

const done = (extra: Partial<QueueItem> = {}) =>
  row("talk", "done", "done", {
    transcriptPath: "C:\\Out\\talk.txt",
    scenario: "summary",
    madeBy: "local",
    ...extra,
  });

let invoked: Array<{ cmd: string; args: Record<string, unknown> }> = [];
let stored: QueueItem[] = [];
let replies: Record<string, (args: Record<string, unknown>) => unknown> = {};
let persisted: AppSettings[] = [];

const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 40)));
const calls = (cmd: string) => invoked.filter((c) => c.cmd === cmd).map((c) => c.args);
const press = async (element: Element) => {
  fireEvent.click(element);
  await settle();
};
const button = (name: string | RegExp) => screen.getByRole("button", { name });
const dialog = () => screen.getByRole("dialog");
const type = (label: string | RegExp, value: string) =>
  fireEvent.change(within(dialog()).getByLabelText(label), { target: { value } });

beforeEach(() => {
  invoked = [];
  persisted = [];
  stored = [done({ summaryIssue: "summaryNotConfigured" })];
  replies = {
    load_ui_queue_state: () => ({ items: stored, disk: {} }),
    read_record_text: () => "Hello.",
    pending_sends: () => [toSummary],
    run_brief_for_item: () => "C:\\Out\\talk.brief.pdf",
    acquire_media_item: () => new Promise(() => {}),
  };
  mockWindows("main");
  mockIPC((cmd, args) => {
    const a = (args ?? {}) as Record<string, unknown>;
    invoked.push({ cmd, args: a });
    return replies[cmd]?.(a) ?? null;
  });
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

async function panel(settings: AppSettings) {
  const view = render(
    <QueuePanel
      settings={settings}
      readinessComplete={true}
      onOpenEngineSettings={() => {}}
      onPersistSettings={async (next) => {
        persisted.push(next);
        view.rerender(<QueuePanel settings={next} readinessComplete={true} />);
      }}
    />,
  );
  await settle();
  return view;
}

async function openRecord(settings: AppSettings) {
  await panel(settings);
  const feed = screen.getByRole("complementary", { name: "Records" });
  await press(within(feed).getByRole("button", { name: /talk/ }));
}

async function toGeminiStep() {
  await openRecord(noService);
  await press(button("Choose a service"));
  await press(within(dialog()).getByRole("radio", { name: /Gemini/ }));
  type("Key", KEY);
}

const noSend = () => {
  expect(calls("grant_send_consent")).toHaveLength(0);
  expect(calls("run_brief_for_item")).toHaveLength(0);
};

describe("choosing the summary service", () => {
  it("says to choose a service and preselects nothing", async () => {
    await openRecord(noService);
    expect(screen.getByText(/Choose a service for summaries/)).toBeInTheDocument();

    await press(button("Choose a service"));
    const radios = within(dialog()).getAllByRole("radio");
    expect(radios).toHaveLength(3);
    for (const radio of radios) expect(radio).not.toBeChecked();
    for (const name of [/On this computer/, /Gemini/, /My own address/]) {
      expect(within(dialog()).getByRole("radio", { name })).toBeInTheDocument();
    }
    expect(within(dialog()).getByRole("button", { name: "Continue" })).toBeDisabled();
    expect(dialog()).toHaveTextContent("For another service you will be asked again.");
  });

  it("asks the add screen to choose a service, not the whole settings", async () => {
    stored = [];
    await panel(noService);
    await press(screen.getByRole("radio", { name: "Summary" }));
    await press(button("Choose a service"));
    expect(dialog()).toHaveTextContent("On this computer");
  });

  it("fills the usual local address and refuses an outside one there", async () => {
    await openRecord(noService);
    await press(button("Choose a service"));
    await press(within(dialog()).getByRole("radio", { name: /On this computer/ }));

    expect(within(dialog()).getByLabelText("Address")).toHaveValue("http://127.0.0.1:11434/v1");
    expect(within(dialog()).queryByLabelText("Key")).toBeNull();
    type(/Name of the language program/, "small");
    expect(within(dialog()).getByRole("button", { name: "Continue" })).toBeEnabled();

    type("Address", "http://192.168.1.4/v1");
    expect(within(dialog()).getByRole("button", { name: "Continue" })).toBeDisabled();
    expect(dialog()).toHaveTextContent("This address is not on this computer");
  });

  it("checks with the typed key, and the key shows up nowhere", async () => {
    const spies = [vi.spyOn(console, "log"), vi.spyOn(console, "error"), vi.spyOn(console, "warn")];
    replies.check_brief_service = () => {
      throw `401 Unauthorized: the key ${KEY} is wrong`;
    };
    await toGeminiStep();
    await press(within(dialog()).getByRole("button", { name: "Check" }));

    expect(calls("check_brief_service")[0]).toMatchObject({
      settings: { briefProvider: "gemini", geminiApiKey: KEY },
    });
    expect(dialog()).toHaveTextContent("The service did not accept the key");
    expect(document.body.innerHTML).not.toContain(KEY);
    expect(calls("append_session_log").map((a) => JSON.stringify(a)).join()).not.toContain(KEY);
    for (const spy of spies) {
      expect(spy.mock.calls.flat().join()).not.toContain(KEY);
      spy.mockRestore();
    }
    expect(persisted).toHaveLength(0);
  });

  it.each([
    ["404 no such name", "The check did not pass"],
    ["401 Unauthorized", "Check that the key is copied whole"],
  ])("speaks of the check, not of a summary or Settings (%s)", async (error, words) => {
    replies.check_brief_service = () => {
      throw error;
    };
    await toGeminiStep();
    await press(within(dialog()).getByRole("button", { name: "Check" }));
    expect(dialog()).toHaveTextContent(words);
    expect(dialog()).not.toHaveTextContent(/in Settings|in the log|could not make it/);
  });

  it("says when the check passed", async () => {
    replies.check_brief_service = () => ({ local: false });
    await toGeminiStep();
    await press(within(dialog()).getByRole("button", { name: "Check" }));
    expect(dialog()).toHaveTextContent("The service answers.");
  });

  it("saves nothing when closed", async () => {
    await toGeminiStep();
    fireEvent.keyDown(dialog(), { key: "Escape" });
    await settle();
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(persisted).toHaveLength(0);
    noSend();
  });

  it("ends with the consent, and the summary starts by itself", async () => {
    await toGeminiStep();
    await press(within(dialog()).getByRole("button", { name: "Continue" }));

    expect(persisted[persisted.length - 1]).toMatchObject({ briefProvider: "gemini", geminiApiKey: KEY });
    expect(calls("pending_sends")[0]).toMatchObject({
      sources: ["https://example.com/talk"],
      summary: true,
    });
    expect(dialog()).toHaveTextContent("Google");
    noSend();

    await press(within(dialog()).getByRole("button", { name: "Allow" }));
    expect(calls("grant_send_consent")).toEqual([{ kind: "summary", host: GOOGLE }]);
    expect(calls("run_brief_for_item")).toHaveLength(1);
    expect(calls("transcribe_artifact")).toHaveLength(0);
  });
});

describe("the consent window", () => {
  const ask = async (settings = ready, extra: Partial<QueueItem> = {}) => {
    stored = [done({ summaryIssue: "summaryFailed", summaryReason: "limit", ...extra })];
    await openRecord(settings);
    const opener = button("Make the summary again");
    opener.focus();
    await press(opener);
    return opener;
  };

  it.each([
    ["Escape", () => fireEvent.keyDown(dialog(), { key: "Escape" })],
    ["the cross", () => fireEvent.click(within(dialog()).getByRole("button", { name: "Close" }))],
    ["Don't send", () => fireEvent.click(within(dialog()).getByRole("button", { name: "Don't send" }))],
  ])("gives no consent and sends nothing on %s", async (_name, close) => {
    const opener = await ask();
    close();
    await settle();
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(opener).toHaveFocus();
    noSend();
  });

  it("keeps the focus inside and does not start on the send button", async () => {
    await ask();
    const box = dialog();
    expect(box).toHaveFocus();
    expect(box).toHaveAttribute("aria-modal", "true");
    expect(box).toHaveAccessibleName("Before anything is sent");
    expect(box).toHaveAccessibleDescription(/ask once/);

    const buttons = within(box).getAllByRole("button");
    const [first, last] = [buttons[0], buttons[buttons.length - 1]];
    last.focus();
    fireEvent.keyDown(last, { key: "Tab" });
    expect(first).toHaveFocus();
    fireEvent.keyDown(first, { key: "Tab", shiftKey: true });
    expect(last).toHaveFocus();
  });

  it("takes what goes from the command, not from its own words", async () => {
    replies.pending_sends = () => [{ ...toSummary, parts: ["text"] }];
    await ask();
    expect(dialog()).toHaveTextContent("the text of the recording");
    expect(dialog()).not.toHaveTextContent("pictures from the video");
    fireEvent.keyDown(dialog(), { key: "Escape" });
    await settle();

    replies.pending_sends = () => [{ ...toSummary, host: "one.example", parts: ["images"] }];
    await press(button("Make the summary again"));
    expect(dialog()).toHaveTextContent("one.example");
    expect(dialog()).toHaveTextContent("the images and scanned pages");
    expect(dialog()).not.toHaveTextContent("the text of the recording");
  });

  it("warns that the service may be paid and says it asks once", async () => {
    await ask();
    expect(dialog()).toHaveTextContent("The service may be paid");
    expect(dialog()).toHaveTextContent("until you change the service");
  });

  it("says speech is recognised here only when it was", async () => {
    replies.pending_sends = () => [{ ...toSummary, parts: ["text"] }];
    await ask();
    expect(dialog()).toHaveTextContent("speech is recognised here");
    cleanup();

    await ask(ready, { madeBy: "cloud" });
    expect(dialog()).not.toHaveTextContent("speech is recognised here");
  });

  it("does not say it when recognition is online, even if sound is already allowed", async () => {
    stored = [row("talk", "pending", "pending", { scenario: "summary" })];
    replies.pending_sends = () => [{ ...toSummary, parts: ["text"] }];
    await panel({
      ...ready,
      transcriptionMode: "httpApi",
      apiBaseUrl: "https://api.one.example/v1",
      apiKey: "made-up",
    });
    await press(screen.getByTestId("start-queue"));
    expect(dialog()).not.toHaveTextContent("speech is recognised here");
  });

  it.each([
    ["recognition", ["audio"], "the sound of the recording", "Don't send, recognise here"],
    ["images", ["images"], "the images and scanned pages", "Don't send"],
  ])("is the same window for %s", async (kind, parts, what, refuse) => {
    stored = [row("talk")];
    replies.pending_sends = () => [{ kind, host: "one.example", local: false, parts }];
    await panel(ready);
    await press(screen.getByTestId("start-queue"));
    expect(dialog()).toHaveTextContent(what);
    expect(dialog()).not.toHaveTextContent("speech is recognised here");
    await press(within(dialog()).getByRole("button", { name: refuse }));
    expect(calls("acquire_media_item")).toHaveLength(0);
    noSend();
  });
});

describe("with a service set up", () => {
  it("makes a summary of a file in no more than 4 actions", async () => {
    stored = [];
    replies["plugin:dialog|open"] = () => ["C:\\In\\call.mp4"];
    await panel(ready);
    let actions = 0;
    const act1 = async (element: Element) => {
      actions += 1;
      await press(element);
    };

    await act1(button("Choose files…"));
    await act1(screen.getByRole("radio", { name: "Summary" }));
    await act1(screen.getByTestId("start-queue"));
    await act1(within(dialog()).getByRole("button", { name: "Allow" }));
    await settle();

    expect(actions).toBeLessThanOrEqual(4);
    expect(calls("acquire_media_item")).toHaveLength(1);
  });
});

describe("a summary that waits for permission", () => {
  it("shows the window once after the run, then makes the summary", async () => {
    stored = [row("talk", "pending", "pending", { scenario: "summary" })];
    // Nothing to ask at the start; the refusal comes while the queue works.
    let asked = 0;
    replies.pending_sends = () => (asked++ === 0 ? [] : [toSummary]);
    replies.acquire_media_item = () => ({
      kind: "completed",
      transcriptPath: "C:\\Out\\talk.txt",
      summary: "Saved",
    });
    let refused = true;
    replies.run_brief_for_item = () => {
      if (refused) throw "consent-required: nothing was sent";
      return "C:\\Out\\talk.brief.pdf";
    };
    await panel(ready);
    await press(screen.getByTestId("start-queue"));
    await settle();

    expect(screen.getAllByRole("dialog")).toHaveLength(1);
    expect(screen.getByTestId("job-status-talk")).toHaveTextContent("waits for permission");

    refused = false;
    await press(within(dialog()).getByRole("button", { name: "Allow" }));
    await settle();
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(calls("run_brief_for_item")).toHaveLength(2);
    expect(screen.getByTestId("job-status-talk")).not.toHaveTextContent("waits for permission");
  });
});

describe("where the text goes", () => {
  it("lists what was allowed and takes it back", async () => {
    let consents = [
      { kind: "summary", host: GOOGLE },
      { kind: "recognition", host: "one.example" },
    ];
    replies.list_send_consents = () => consents;
    replies.revoke_send_consent = (args) => {
      consents = consents.filter((c) => c.kind !== args.kind);
      return null;
    };
    render(<SendConsents />);
    await settle();

    const block = screen.getByTestId("send-consents");
    expect(block).toHaveTextContent("Google");
    expect(block).toHaveTextContent("one.example");
    await press(button("Revoke: the summary, Google"));

    expect(calls("revoke_send_consent")).toEqual([{ kind: "summary", host: GOOGLE }]);
    expect(block).not.toHaveTextContent("Google");
    expect(block).toHaveTextContent("one.example");
  });

  it("says when nothing is allowed", async () => {
    replies.list_send_consents = () => [];
    render(<SendConsents />);
    await settle();
    expect(screen.getByTestId("send-consents")).toHaveTextContent("Nothing is allowed yet");
  });
});
