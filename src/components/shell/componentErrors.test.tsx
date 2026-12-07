/** Card 116: an error of a record leads to the component that solves it. */
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import "../../i18n";
import { classifyError } from "../../lib/errorCatalog";
import { useComponents } from "../../lib/useComponents";
import type { ComponentStatus } from "../../types/components";
import type { QueueItem } from "../../types/queue";
import { type AppSettings, defaultAppSettings } from "../../types/settings";
import { RecordView } from "./RecordView";

const STALE = "yt-dlp failed (exit 1) [extractorStale]: ERROR: [youtube] x: unable to extract";
const NO_JS = "yt-dlp failed (exit 1) [noJsRuntime]: ERROR: Requested format is not available";
const MISSING = "ffmpeg not found (settings or folder next to app) [componentMissing:ffmpeg]";
const BROKEN = "Failed to spawn process: bad image (os error 193) [componentBroken:ffmpeg]";

const status = (name: string, over: Partial<ComponentStatus> = {}): ComponentStatus => ({
  name,
  installed: "1",
  previous: null,
  available: "1",
  updateAvailable: false,
  compatible: true,
  busy: false,
  source: "downloaded",
  activeVersion: "1",
  error: null,
  sizeBytes: 1024,
  diskBytes: 1024,
  ...over,
});
const absent = { source: null, installed: null, activeVersion: null } as const;
const newer = { updateAvailable: true, available: "2" } as const;

let statuses: ComponentStatus[] = [];
let calls: Array<[string, unknown]> = [];
let updateFails: unknown = null;

beforeEach(() => {
  statuses = ["yt-dlp", "deno", "ffmpeg"].map((n) => status(n));
  calls = [];
  updateFails = null;
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Windows NT 10.0");
  mockWindows("main");
  mockIPC((cmd, args) => {
    if (cmd === "components_statuses") return statuses;
    if (cmd === "models_statuses") return [];
    if (cmd === "components_update") {
      calls.push([cmd, args]);
      if (updateFails) throw updateFails;
      const { name } = args as { name: string };
      statuses = statuses.map((s) => (s.name === name ? status(name) : s));
      return null;
    }
    return null;
  });
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  vi.restoreAllMocks();
});

const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 30)));

const row = (detail: string, source = "https://youtube.com/watch?v=demo"): QueueItem => ({
  id: "a",
  kind: "url",
  source,
  displayLabel: "demo",
  language: null,
  acquire: { status: "error", attempts: 1, detail, failedAt: 1 },
  transcribe: { status: "pending", attempts: 0 },
});

type Props = Parameters<typeof RecordView>[0];
const spies = () => ({
  onRetry: vi.fn(),
  onOpenSetting: vi.fn(),
  onFix: vi.fn(),
});

async function view(
  item: QueueItem,
  { settings = {}, over = {} }: { settings?: Partial<AppSettings>; over?: Partial<Props> } = {},
) {
  const seen = spies();
  const all: AppSettings = { ...defaultAppSettings, outputDir: "C:\\Out", ...settings };
  const none = () => {};
  function Harness() {
    const components = useComponents(none);
    return (
      <RecordView
        item={item}
        progress={undefined}
        primary="retry"
        retryDisabled={false}
        continueDisabled={false}
        briefRunning={false}
        showBrief={false}
        inRun={false}
        signIn={{ cookiesFromBrowser: "none", cookiesProfile: null }}
        settings={all}
        components={components}
        onStop={none}
        onUseFirefox={none}
        onContinue={none}
        onRedo={none}
        onRemove={none}
        onOpenFile={none}
        onReveal={none}
        onBrief={none}
        onCancelBrief={none}
        onLanguageChange={none}
        onOpenSubtaskLink={none}
        {...seen}
        {...over}
      />
    );
  }
  render(<Harness />);
  await settle();
  return seen;
}

const problem = () => screen.getByTestId("record-problem");
const button = (name: string) => within(problem()).queryByRole("button", { name });
const retryInProblem = () =>
  within(problem())
    .queryAllByRole("button")
    .find((b) => b.textContent?.includes("↻"));
const press = async (name: string) => {
  fireEvent.click(button(name)!);
  await settle();
};
const spoken = () => within(problem()).getByRole("status");

const FIX_BUTTONS = [
  "Update the YouTube helper",
  "Update the link downloader",
  "Update the component",
  "Install the missing component",
  "Download again",
];

describe("the code of a failure names the component", () => {
  it.each([
    [STALE, "downloaderOutdated", "yt-dlp"],
    [NO_JS, "noJsRuntime", "deno"],
    [MISSING, "componentMissing", "ffmpeg"],
    [BROKEN, "componentBroken", "ffmpeg"],
    ["Failed to spawn whisper-cli: x [componentBroken:whisper-cli]", "componentBroken", "whisper-cli"],
    ["yt-dlp not found (needed for URLs) [componentMissing:yt-dlp]", "componentMissing", "yt-dlp"],
  ])("%s", (detail, code, component) => {
    expect(classifyError({ detail, stage: "acquire", kind: "url" })).toMatchObject({
      code,
      component,
    });
  });

  it("names none without a code from the program", () => {
    expect(
      classifyError({ detail: "ffmpeg not found (settings)", stage: "acquire", kind: "url" })
        .component,
    ).toBeUndefined();
  });
});

describe("each code has its own button", () => {
  it.each([
    ["YouTube changed", STALE, "yt-dlp", newer, "Update the YouTube helper"],
    ["no helper", NO_JS, "deno", absent, "Install the missing component"],
    ["not installed", MISSING, "ffmpeg", absent, "Install the missing component"],
    ["damaged store", MISSING, "ffmpeg", { ...absent, error: "bad pointer" }, "Download again"],
  ] as const)("%s", async (_, detail, name, over, label) => {
    statuses = [status(name, over)];
    await view(row(detail));

    expect(button(label)).toHaveClass("primary");
    expect(button(label)).toHaveAccessibleDescription(/./);
    expect(FIX_BUTTONS.filter((b) => button(b))).toEqual([label]);
    await press(label);
    expect(calls).toEqual([["components_update", { name }]]);
  });

  it("downloads a damaged program anew although its version is the offered one", async () => {
    await view(row(BROKEN));

    await press("Download again");
    expect(calls).toEqual([["components_update", { name: "ffmpeg", redownload: true }]]);
  });

  it("names a link of another site without YouTube", async () => {
    statuses = [status("yt-dlp", newer)];
    await view(row(STALE, "https://www.tiktok.com/@a/video/1"));

    expect(button("Update the link downloader")).not.toBeNull();
    expect(problem()).not.toHaveTextContent("YouTube");
  });

  it("opens the components", async () => {
    statuses = [status("yt-dlp", newer)];
    const seen = await view(row(STALE));

    await press("Open Components");
    expect(seen.onOpenSetting).toHaveBeenCalledWith("components");
  });
});

describe("after a download", () => {
  it("offers to retry and does not retry by itself", async () => {
    statuses = [status("yt-dlp", newer)];
    const seen = await view(row(STALE));
    expect(retryInProblem()).toBeUndefined();

    await press("Update the YouTube helper");

    expect(seen.onRetry).not.toHaveBeenCalled();
    expect(button("Update the YouTube helper")).toBeNull();
    expect(spoken()).toHaveTextContent("Done. Press “Retry”");
    expect(spoken()).toHaveAttribute("aria-live", "polite");
    fireEvent.click(retryInProblem()!);
    expect(seen.onRetry).toHaveBeenCalledTimes(1);
  });

  it("does not call an older download a fix of a newer failure", async () => {
    await view({
      ...row(STALE),
      acquire: { status: "error", attempts: 2, detail: STALE, failedAt: Date.now() + 60_000 },
    });

    expect(spoken()).toHaveTextContent("no newer update");
  });

  it("offers to retry when the part is already there", async () => {
    await view(row(MISSING));

    expect(retryInProblem()).toBeDefined();
    expect(FIX_BUTTONS.filter((b) => button(b))).toEqual([]);
  });
});

describe("no newer update", () => {
  it("says so and offers no update", async () => {
    const seen = await view(row(STALE));

    expect(spoken()).toHaveTextContent(
      "There is no newer update yet. Wait or set your own path.",
    );
    expect(FIX_BUTTONS.filter((b) => button(b))).toEqual([]);
    await press("Set your own path");
    expect(seen.onOpenSetting).toHaveBeenCalledWith("ytDlpPath");
  });

  it("says so after a download that found no connection", async () => {
    statuses = [status("yt-dlp", newer)];
    updateFails = { code: "network", message: "x" };
    await view(row(STALE));

    await press("Update the YouTube helper");

    expect(button("Update the YouTube helper")).toBeNull();
    expect(spoken()).toHaveTextContent("no connection");
    expect(spoken()).toHaveTextContent("There is no newer update yet");
    expect(button("Try the download once more")).not.toHaveClass("primary");
  });

  it("tells another failure of a download", async () => {
    statuses = [status("yt-dlp", newer)];
    updateFails = { code: "no_space", message: "x", neededMb: 40, freeMb: 2 };
    await view(row(STALE));

    await press("Update the YouTube helper");

    expect(spoken()).toHaveTextContent("40 MB");
    expect(button("Update the YouTube helper")).toBeNull();
  });
});

describe("a program of one's own", () => {
  it.each([
    [STALE, "yt-dlp", "ytDlpPath", "D:\\Own\\yt-dlp.exe"],
    [BROKEN, "ffmpeg", "ffmpegPath", "D:\\Own\\ffmpeg.exe"],
  ] as const)("is left alone: %s", async (detail, name, field, path) => {
    statuses = [status(name, { ...newer, source: "manual" })];
    const seen = await view(row(detail), { settings: { [field]: path } });

    expect(spoken()).toHaveTextContent(`Your program at ${path} is used — we do not change it.`);
    expect(FIX_BUTTONS.filter((b) => button(b))).toEqual([]);
    expect(calls).toEqual([]);
    await press("Change the path");
    expect(seen.onOpenSetting).toHaveBeenCalledWith(field);
  });
});

describe("a refusal of the site keeps its own block", () => {
  it.each([
    "yt-dlp failed (exit 1) [botCheck]: Sign in to confirm you're not a bot",
    "yt-dlp failed (exit 1) [rateLimited]: ERROR: HTTP Error 429",
  ])("%s", async (detail) => {
    statuses = [status("yt-dlp", newer), status("deno", absent)];
    await view(row(detail));

    expect(screen.getByTestId("refused-next")).toBeVisible();
    for (const name of [...FIX_BUTTONS, "Open Components"]) {
      expect(screen.queryByRole("button", { name })).toBeNull();
    }
    expect(classifyError({ detail, stage: "acquire", kind: "url" }).component).toBeUndefined();
  });
});
