/** Card 116: an error of a record leads to the component that solves it. */
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import "../../i18n";
import { classifyError } from "../../lib/errorCatalog";
import { type ComponentsStore, useComponents } from "../../lib/useComponents";
import en from "../../locales/en/shell.json";
import ru from "../../locales/ru/shell.json";
import uk from "../../locales/uk/shell.json";
import type { ComponentStatus } from "../../types/components";
import type { QueueItem } from "../../types/queue";
import { type AppSettings, defaultAppSettings } from "../../types/settings";
import { RecordView } from "./RecordView";

const STALE = "yt-dlp failed (exit 1) [extractorStale]: ERROR: [youtube] x: unable to extract";
const NO_JS = "yt-dlp failed (exit 1) [noJsRuntime]: ERROR: Requested format is not available";
const MISSING = "ffmpeg not found (settings or folder next to app) [componentMissing:ffmpeg]";
const BROKEN = "Failed to spawn process: bad image (os error 193) [componentBroken:ffmpeg]";

const UPDATE = "Update link downloading";
const INSTALL_DENO = "Install the program: YouTube helper";
const INSTALL_FFMPEG = "Install the program: sound and video";
const OPEN = "Open program settings";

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
  sourceHost: "github.com",
  ...over,
});
const absent = { source: null, installed: null, activeVersion: null } as const;
const newer = { updateAvailable: true, available: "2" } as const;

let statuses: ComponentStatus[] | Promise<ComponentStatus[]> = [];
let calls: Array<[string, unknown]> = [];
let updateFails: unknown = null;
let checkFails: unknown = null;
/** While set, a download or a check does not end. */
let gate: Promise<void> | null = null;
let release: () => void = () => {};
const hold = () => {
  gate = new Promise<void>((r) => (release = r));
};

beforeEach(() => {
  statuses = ["yt-dlp", "deno", "ffmpeg"].map((n) => status(n));
  calls = [];
  updateFails = checkFails = gate = null;
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Windows NT 10.0");
  mockWindows("main");
  mockIPC(async (cmd, args) => {
    if (cmd === "components_statuses") return statuses;
    if (cmd === "models_statuses") return [];
    if (cmd === "components_cancel") return false;
    if (cmd === "components_check") {
      calls.push([cmd, args]);
      if (gate) await gate;
      if (checkFails) throw checkFails;
      return (statuses as ComponentStatus[])[0];
    }
    if (cmd === "components_update") {
      calls.push([cmd, args]);
      if (gate) await gate;
      if (updateFails) throw updateFails;
      const { name } = args as { name: string };
      statuses = (statuses as ComponentStatus[]).map((s) => (s.name === name ? status(name) : s));
      return null;
    }
    return null;
  });
});

afterEach(async () => {
  release();
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  vi.restoreAllMocks();
});

const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 30)));

const row = (
  detail: string,
  source = "https://youtube.com/watch?v=demo",
  failedAt = 1,
): QueueItem => ({
  id: "a",
  kind: "url",
  source,
  displayLabel: "demo",
  language: null,
  acquire: { status: "error", attempts: 1, detail, failedAt },
  transcribe: { status: "pending", attempts: 0 },
});

type Props = Parameters<typeof RecordView>[0];

async function view(
  item: QueueItem,
  { settings = {}, over = {} }: { settings?: Partial<AppSettings>; over?: Partial<Props> } = {},
) {
  const seen = {
    onRetry: vi.fn(),
    onOpenSetting: vi.fn(),
    onFix: vi.fn(),
    onAddAgain: vi.fn(),
    setItem: (_: QueueItem) => {},
    store: null as unknown as ComponentsStore,
  };
  const all: AppSettings = { ...defaultAppSettings, outputDir: "C:\\Out", ...settings };
  const none = () => {};
  function Harness() {
    const components = useComponents(none);
    const [shown, setShown] = useState(item);
    seen.setItem = setShown;
    seen.store = components;
    return (
      <RecordView
        item={shown}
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
        onRetry={seen.onRetry}
        onOpenSetting={seen.onOpenSetting}
        onFix={seen.onFix}
        onAddAgain={seen.onAddAgain}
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
const retryIn = (root: ParentNode) =>
  [...root.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent?.includes("↻"));
const retryInProblem = () => retryIn(problem());
const retryUnder = () => retryIn(document.querySelector(".record-actions")!);
const press = async (name: string) => {
  button(name)!.focus();
  fireEvent.click(button(name)!);
  await settle();
};
const spoken = () => within(problem()).getByRole("status");
const downloads = () => calls.filter(([cmd]) => cmd === "components_update");
/** The buttons of the block that download something. */
const fixButtons = () =>
  within(problem())
    .queryAllByRole("button")
    .map((b) => b.textContent ?? "")
    .filter((b) => /^(Update|Install|Download again|Try the download)/.test(b));

describe("the code of a failure names the component", () => {
  it.each([
    [STALE, "downloaderOutdated", "yt-dlp"],
    [NO_JS, "noJsRuntime", "deno"],
    [MISSING, "componentMissing", "ffmpeg"],
    [BROKEN, "componentBroken", "ffmpeg"],
    ["Failed to spawn whisper-cli: x [componentBroken:whisper-cli]", "componentBroken", "whisper-cli"],
    ["yt-dlp not found (needed for URLs) [componentMissing:yt-dlp]", "componentMissing", "yt-dlp"],
    ["Failed to spawn process: x [componentBundled:ffmpeg]", "componentBroken", "ffmpeg"],
    ["Failed to spawn process: x [componentOwn:ffmpeg]\n", "componentBroken", "ffmpeg"],
  ])("%s", (detail, code, component) => {
    expect(classifyError({ detail, stage: "acquire", kind: "url" })).toMatchObject({
      code,
      component,
    });
  });

  it.each([
    "ffmpeg not found (settings)",
    "ERROR: a title with [componentBroken:ffmpeg] inside it and words after",
  ])("names none without a code of the program at the end: %s", (detail) => {
    expect(classifyError({ detail, stage: "acquire", kind: "url" }).component).toBeUndefined();
  });
});

describe("each code has its own button", () => {
  it.each([
    ["YouTube changed", STALE, "yt-dlp", newer, UPDATE],
    ["no helper", NO_JS, "deno", absent, INSTALL_DENO],
    ["not installed", MISSING, "ffmpeg", absent, INSTALL_FFMPEG],
    ["damaged store", MISSING, "ffmpeg", { ...absent, error: "bad pointer" }, "Download again"],
  ] as const)("%s", async (_, detail, name, over, label) => {
    statuses = [status(name, over)];
    await view(row(detail));

    expect(button(label)).toHaveClass("primary");
    expect(button(label)).toHaveAccessibleDescription(/./);
    expect(fixButtons()).toEqual([label]);
    await press(label);
    expect(downloads()).toEqual([["components_update", { name }]]);
  });

  it("downloads a damaged program anew although its version is the offered one", async () => {
    await view(row(BROKEN));

    await press("Download again");
    expect(downloads()).toEqual([["components_update", { name: "ffmpeg", redownload: true }]]);
  });

  it("says before the press where the download comes from", async () => {
    statuses = [status("yt-dlp", newer)];
    await view(row(STALE));

    expect(spoken()).toHaveTextContent("Press — we will download the new version.");
    expect(problem()).toHaveTextContent("from github.com; your recordings are not sent anywhere");
    expect(spoken()).not.toHaveTextContent(/Downloading|component|helper/i);
    // Small, after the words about the press.
    const from = within(problem()).getByText(/from github\.com/);
    expect(spoken().compareDocumentPosition(from)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
  });

  it("opens the settings of the programs", async () => {
    statuses = [status("yt-dlp", newer)];
    const seen = await view(row(STALE));

    await press(OPEN);
    expect(seen.onOpenSetting).toHaveBeenCalledWith("components");
  });

  it("has one thing to unfold", async () => {
    statuses = [status("yt-dlp", newer)];
    await view(row(STALE));

    expect(document.querySelectorAll(".record details")).toHaveLength(1);
    expect(retryUnder()).toBeEnabled();
  });
});

describe("a Deno that is there and does not start", () => {
  it("is downloaded again", async () => {
    await view(row(NO_JS));

    expect(problem()).toHaveTextContent("The YouTube helper does not start.");
    expect(spoken()).toHaveTextContent("installed but does not start");
    await press("Download again");
    expect(downloads()).toEqual([["components_update", { name: "deno", redownload: true }]]);
  });

  it("is not downloaded when a bundled copy would stay in use", async () => {
    statuses = [status("deno", { source: "bundled" })];
    await view(row(NO_JS));

    expect(spoken()).toHaveTextContent("next to the app");
    expect(fixButtons()).toEqual([]);
  });
});

describe("a copy a download would not replace", () => {
  it.each([
    ["Failed to spawn process: x [componentBundled:ffmpeg]", "next to the app"],
    ["Failed to spawn process: x [componentOwn:ffmpeg]", "You set your own program."],
  ])("%s", async (detail, words) => {
    await view(row(detail));

    expect(spoken()).toHaveTextContent(words);
    expect(fixButtons()).toEqual([]);
  });
});

describe("focus and the running download", () => {
  it("goes to Cancel and then to Retry", async () => {
    statuses = [status("yt-dlp", newer)];
    await view(row(STALE));
    hold();

    await press(UPDATE);
    expect(button("Cancel")).toHaveFocus();
    expect(retryUnder()).toBeDisabled();
    expect(retryUnder()).toHaveAccessibleDescription(/after the download/);

    release();
    await settle();
    expect(retryInProblem()).toHaveFocus();
  });

  it("goes to the next button after a download that failed", async () => {
    statuses = [status("yt-dlp", newer)];
    updateFails = { code: "network" };
    await view(row(STALE));

    await press(UPDATE);
    expect(button("Try the download once more")).toHaveFocus();
  });

  it("downloads once for two presses", async () => {
    statuses = [status("yt-dlp", newer)];
    await view(row(STALE));
    hold();
    const first = button(UPDATE)!;

    fireEvent.click(first);
    fireEvent.click(first);
    await settle();
    expect(downloads()).toHaveLength(1);
  });

  it("says that it could not be cancelled", async () => {
    statuses = [status("yt-dlp", newer)];
    await view(row(STALE));
    hold();
    await press(UPDATE);

    await press("Cancel");
    expect(spoken()).toHaveTextContent("Could not cancel");
  });

  it("waits while another record is worked on", async () => {
    statuses = [status("yt-dlp", newer)];
    await view(row(STALE), { over: { retryDisabled: true } });

    expect(button(UPDATE)).toBeDisabled();
    expect(button(UPDATE)).toHaveAccessibleDescription(/Another record is being worked on/);
  });

  it("waits while the program is being checked on the other screen", async () => {
    statuses = [status("yt-dlp", newer)];
    const seen = await view(row(STALE));
    hold();

    act(() => void seen.store.check("yt-dlp"));
    await settle();
    expect(button(UPDATE)).toBeDisabled();
    expect(button(UPDATE)).toHaveAccessibleDescription(/checked or changed/);
  });
});

describe("after a download", () => {
  it("calms down, offers to retry and does not retry by itself", async () => {
    statuses = [status("yt-dlp", newer)];
    const seen = await view(row(STALE));
    expect(retryInProblem()).toBeUndefined();

    await press(UPDATE);

    expect(seen.onRetry).not.toHaveBeenCalled();
    expect(button(UPDATE)).toBeNull();
    expect(problem()).toHaveClass("record-problem--done");
    expect(problem()).toHaveTextContent("Link downloading is updated — press “Retry”");
    expect(problem()).not.toHaveTextContent("out of date");
    expect(spoken()).toHaveTextContent("Done. Press “Retry”");
    expect(spoken()).toHaveAttribute("aria-live", "polite");
    fireEvent.click(retryInProblem()!);
    expect(seen.onRetry).toHaveBeenCalledTimes(1);
  });

  it("does not call an older download a fix of a newer failure", async () => {
    statuses = [status("yt-dlp", newer)];
    const seen = await view(row(STALE));
    await press(UPDATE);
    expect(retryInProblem()).toBeDefined();

    act(() => seen.setItem(row(STALE, undefined, Date.now() + 60_000)));
    await settle();

    expect(problem()).not.toHaveClass("record-problem--done");
    expect(spoken()).toHaveTextContent("no newer version");
  });

  it("offers to retry when the part is already there", async () => {
    await view(row(MISSING));

    expect(retryInProblem()).toBeDefined();
    expect(problem()).toHaveClass("record-problem--done");
    expect(fixButtons()).toEqual([]);
  });
});

describe("no newer version", () => {
  it("says what was checked and offers no update", async () => {
    const seen = await view(row(STALE));

    expect(spoken()).toHaveTextContent(
      /There is no newer version yet \(checked: \d.*, you have 1\)/,
    );
    expect(spoken()).toHaveTextContent("download the video as a file");
    expect(fixButtons()).toEqual([]);
    expect(button(OPEN)).not.toBeNull();
    await press("Check again");
    expect(calls).toEqual([["components_check", { name: "yt-dlp" }]]);
    await press("Add a file");
    expect(seen.onAddAgain).toHaveBeenCalled();
  });

  it("does not call a failed check a failed download", async () => {
    checkFails = { code: "network" };
    await view(row(STALE));

    await press("Check again");

    expect(spoken()).not.toHaveTextContent("The download failed");
    expect(spoken()).toHaveTextContent("no newer version");
  });

  it("says so after an update that found no connection", async () => {
    statuses = [status("yt-dlp", newer)];
    updateFails = { code: "network" };
    await view(row(STALE));

    await press(UPDATE);

    expect(button(UPDATE)).toBeNull();
    expect(spoken()).toHaveTextContent("no connection");
    expect(spoken()).toHaveTextContent("There is no newer update yet");
    expect(button("Try the download once more")).not.toHaveClass("primary");
  });

  it("does not speak of updates after an install that found no connection", async () => {
    statuses = [status("ffmpeg", absent)];
    updateFails = { code: "network" };
    await view(row(MISSING));

    await press(INSTALL_FFMPEG);

    expect(spoken()).toHaveTextContent("no connection. Check the internet");
    expect(spoken()).not.toHaveTextContent("newer");
  });

  it.each([
    [{ code: "no_space", neededMb: 40, freeMb: 2 }, "40 MB needed, 2 MB free"],
    [{ code: "busy" }, "is busy"],
    [{ code: "incompatible" }, "newer version of the app"],
    [{ code: "disk" }, "Could not write the file"],
    [{ code: "damaged" }, "records of this program are damaged"],
  ])("tells a failure of a download: %o", async (failure, words) => {
    statuses = [status("yt-dlp", newer)];
    updateFails = failure;
    await view(row(STALE));

    await press(UPDATE);

    expect(spoken()).toHaveTextContent(words);
  });
});

describe("a program of one's own", () => {
  it.each([
    [STALE, "yt-dlp", "ytDlpPath", "D:\\Own\\yt-dlp.exe"],
    [BROKEN, "ffmpeg", "ffmpegPath", "D:\\Own\\ffmpeg.exe"],
  ] as const)("is left alone: %s", async (detail, name, field, path) => {
    statuses = [status(name, { ...newer, source: "manual" })];
    const seen = await view(row(detail), { settings: { [field]: path } });

    expect(spoken()).toHaveTextContent(`You set your own program: ${path}. We do not change it.`);
    expect(fixButtons()).toEqual([]);
    expect(calls).toEqual([]);
    await press("Change the path");
    expect(seen.onOpenSetting).toHaveBeenCalledWith(field);
  });

  it("is told without a path when the window knows none", async () => {
    statuses = [status("yt-dlp", { source: "manual" })];
    await view(row(STALE));

    expect(spoken()).toHaveTextContent("You set your own program. We do not change it.");
  });

  it("is told as gone", async () => {
    statuses = [status("ffmpeg", { source: "manual" })];
    await view(row(MISSING), { settings: { ffmpegPath: "D:\\Gone\\ffmpeg.exe" } });

    expect(spoken()).toHaveTextContent("There is no program at your path D:\\Gone\\ffmpeg.exe");
  });

  it("covers an own setting of Deno", async () => {
    await view(row(NO_JS), { settings: { ytDlpJsRuntimes: "node" } });

    expect(spoken()).toHaveTextContent("your own setting of the YouTube helper (node)");
    expect(fixButtons()).toEqual([]);
  });
});

describe("states without a download", () => {
  it("another system", async () => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Macintosh");
    statuses = [status("yt-dlp", absent)];
    await view(row(STALE));

    expect(spoken()).toHaveTextContent("This build cannot download it");
    expect(fixButtons()).toEqual([]);
  });

  it("a busy program", async () => {
    statuses = [status("yt-dlp", { ...newer, busy: true })];
    await view(row(STALE));

    expect(spoken()).toHaveTextContent("It is busy now");
    expect(fixButtons()).toEqual([]);
  });

  it("statuses not read yet", async () => {
    statuses = new Promise(() => {});
    await view(row(STALE));

    expect(spoken()).toHaveTextContent("Checking what is installed");
    expect(fixButtons()).toEqual([]);
  });
});

describe("a refusal of the site keeps its own block", () => {
  it.each([
    "yt-dlp failed (exit 1) [botCheck]: Sign in to confirm you're not a bot",
    "yt-dlp failed (exit 1) [rateLimited]: ERROR: HTTP Error 429",
    "yt-dlp failed (exit 1) [rateLimited]: ERROR: rate-limited by YouTube",
    "yt-dlp failed (exit 1) [signInRequired]: ERROR: [youtube] x: Private video. Sign in",
  ])("%s", async (detail) => {
    statuses = [status("yt-dlp", newer), status("deno", absent)];
    await view(row(detail));

    expect(screen.getByTestId("refused-next")).toBeVisible();
    expect(screen.queryByTestId("record-problem")).toBeNull();
    expect(screen.queryByRole("button", { name: OPEN })).toBeNull();
    expect(classifyError({ detail, stage: "acquire", kind: "url" }).component).toBeUndefined();
  });

  it("is not offered for a sign-in demanded by another site", async () => {
    await view(
      row(
        "yt-dlp failed (exit 1) [signInRequired]: ERROR: [Instagram] x: login required",
        "https://www.instagram.com/p/x",
      ),
    );

    expect(screen.queryByTestId("refused-next")).toBeNull();
    expect(problem()).toHaveTextContent("only to people who are signed in");
  });
});

describe("the words", () => {
  const keys = (o: object, at = ""): string[] =>
    Object.entries(o).flatMap(([k, v]) =>
      typeof v === "object" ? keys(v, `${at}${k}.`) : [`${at}${k}`],
    );

  it.each([
    ["ru", ru],
    ["uk", uk],
  ])("of a fix are all there in %s", (_, words) => {
    expect(keys(words.fix).sort()).toEqual(keys(en.fix).sort());
  });
});
