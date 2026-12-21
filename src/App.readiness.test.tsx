/** Card 205: no panel over the screens; readiness is a line in the foot of "New record" and a mark on Components. */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import App from "./App";
import { defaultAppSettings } from "./types/settings";

const read = (path: string) => readFileSync(join(process.cwd(), path), "utf8");

async function settle() {
  await act(async () => {
    await new Promise((r) => setTimeout(r, 40));
  });
}

const found = { ffmpegFound: true, ffmpegPath: "f", ytDlpFound: true, ytDlpPath: "y", whisperCliFound: false, whisperCliPath: null, whisperModelReady: false };

const record = (id: string, kind: "url" | "file", source: string) => ({
  id,
  kind,
  source,
  displayLabel: id,
  language: null,
  acquire: { status: "pending", attempts: 0 },
  transcribe: { status: "pending", attempts: 0 },
});

let deps: Record<string, unknown>;
let components: unknown[];
let queue: unknown[];

beforeEach(() => {
  localStorage.clear();
  deps = found;
  components = [];
  queue = [];
  mockWindows("main");
  mockIPC((cmd) => {
    if (cmd === "load_settings") {
      return { ...defaultAppSettings, outputDir: "C:\\Out", transcriptionMode: "browserWhisper", onboardingCompleted: true };
    }
    if (cmd === "check_dependencies") return deps;
    if (cmd === "components_statuses") return components;
    if (cmd === "load_ui_queue_state") return { items: queue, disk: {} };
    if (cmd === "list_whisper_models") return [];
    if (cmd === "default_documents_dir") return "C:\\Docs";
    return null;
  });
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

describe("no global panel", () => {
  it("has no readiness panel in the frame, with or without a lack", async () => {
    render(<App />);
    await settle();
    expect(screen.queryByTestId("readiness-panel")).toBeNull();
    cleanup();
    deps = { ...found, ffmpegFound: false };
    render(<App />);
    await settle();
    expect(screen.queryByTestId("readiness-panel")).toBeNull();
    expect(screen.queryByTestId("readiness-open-settings")).toBeNull();
  });

  it("is gone from the sources", () => {
    expect(() => read("src/components/ReadinessPanel.tsx")).toThrow();
    expect(read("src/App.tsx")).not.toMatch(/ReadinessPanel|lackOf/);
  });
});

describe("the line in the foot of the new record", () => {
  it("says in plain words that a component is missing, with a button to Components", async () => {
    deps = { ...found, ffmpegFound: false };
    render(<App />);
    await settle();
    const line = screen.getByTestId("not-ready");
    expect(line).toHaveTextContent(/component/i);
    expect(line.textContent).not.toMatch(/ffmpeg|yt-dlp|model/i);
    // In the foot: after the field of links.
    expect(
      screen.getByTestId("url-input").compareDocumentPosition(line) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    fireEvent.click(within(line).getByRole("button"));
    await settle();
    expect(screen.getByTestId("open-components")).toHaveAttribute("aria-current", "page");
  });

  it("does not block a local file when yt-dlp is missing, and blocks a link", async () => {
    deps = { ...found, ytDlpFound: false };
    queue = [record("local", "file", "C:\\media\\a.mp4")];
    render(<App />);
    await settle();
    expect(screen.queryByTestId("not-ready")).toBeNull();
    expect(screen.getByTestId("start-queue")).toBeEnabled();
    cleanup();
    queue = [];
    render(<App />);
    await settle();
    expect(screen.queryByTestId("not-ready")).toBeNull();
    fireEvent.change(screen.getByTestId("url-input"), { target: { value: "https://example.com/v" } });
    await settle();
    expect(screen.getByTestId("not-ready")).toHaveTextContent(/component/i);
    expect(screen.getByTestId("not-ready").textContent).not.toMatch(/ffmpeg|yt-dlp|model/i);
  });
});

describe("the mark on Components", () => {
  it("shows when a component is missing and goes when nothing is", async () => {
    deps = { ...found, ytDlpFound: false };
    render(<App />);
    await settle();
    const item = screen.getByTestId("open-components");
    expect(within(item).getByTestId("components-mark")).toBeInTheDocument();
    expect(item).toHaveAccessibleName(/component/i);
    cleanup();
    deps = found;
    render(<App />);
    await settle();
    expect(within(screen.getByTestId("open-components")).queryByTestId("components-mark")).toBeNull();
  });

  it("shows for an update of a component", async () => {
    components = [{ name: "ffmpeg", installed: "1", updateAvailable: true, compatible: true, busy: false, source: "downloaded" }];
    render(<App />);
    await settle();
    expect(within(screen.getByTestId("open-components")).getByTestId("components-mark")).toBeInTheDocument();
  });
});

describe("one source", () => {
  it("is setupNeed: no NotReady, no second calculation", () => {
    for (const file of ["src/components/QueuePanel.tsx", "src/components/shell/JobScreen.tsx", "src/components/shell/AddScreen.tsx"]) {
      expect(read(file), file).not.toMatch(/\bNotReady\b/);
    }
    expect(read("src/components/QueuePanel.tsx")).toMatch(/setupNeed/);
    expect(read("src/App.tsx")).toMatch(/setupNeed/);
  });
});
