/** Card 204: the frame, with no bar over the window. */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import App from "./App";
import { defaultAppSettings } from "./types/settings";

const css = readFileSync(join(process.cwd(), "src/App.css"), "utf8");

async function settle() {
  await act(async () => {
    await new Promise((r) => setTimeout(r, 40));
  });
}

const record = (id: string) => ({
  id,
  kind: "url",
  source: `https://example.com/${id}`,
  displayLabel: id,
  language: null,
  acquire: { status: "done", attempts: 1 },
  transcribe: { status: "done", attempts: 1 },
  transcriptPath: `C:\\Out\\${id}.txt`,
});

beforeEach(() => {
  localStorage.clear();
  mockWindows("main");
  mockIPC((cmd) => {
    if (cmd === "load_settings") return { ...defaultAppSettings, outputDir: "C:\\Out" };
    if (cmd === "load_ui_queue_state") return { items: [record("first"), record("second")], disk: {} };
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

const column = () => document.querySelector<HTMLElement>(".side-host")!;

describe("the frame has no top bar", () => {
  it("has no header, no banner and no language switcher over the screen", async () => {
    render(<App />);
    await settle();
    expect(document.querySelector(".app-header, .app-root > header, .app-frame > header")).toBeNull();
    expect(screen.queryByTestId("header-language-switcher")).toBeNull();
  });

  it("leaves the language to Settings, and the log to Help", async () => {
    render(<App />);
    await settle();
    // The screens do not show the log.
    expect(document.querySelector(".log-toggle")).toBeNull();
    expect(screen.queryByRole("button", { name: "Details ▾" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Hide details ▴" })).toBeNull();

    fireEvent.click(screen.getByTestId("open-preferences-header"));
    await settle();
    expect(document.querySelector('[data-setting="uiLanguage"]')).not.toBeNull();

    fireEvent.click(screen.getByTestId("open-help"));
    await settle();
    const diagnostics = within(screen.getByTestId("help-diagnostics-log"));
    expect(diagnostics.getByRole("button", { name: "Open log file" })).toBeInTheDocument();
    expect(diagnostics.getByRole("button", { name: "Copy log" })).toBeInTheDocument();
  });
});

describe("the left column", () => {
  it("holds the name, the feed and, at the foot, Components, Settings and Help", async () => {
    render(<App />);
    await settle();
    const side = within(column());
    expect(side.getByRole("heading", { level: 1 })).toHaveTextContent("Video to Text");
    const aside = column().querySelector<HTMLElement>("aside.feed")!;
    expect(aside).not.toBeNull();
    const nav = within(aside).getByRole("navigation", { name: "Sections" });
    const places = within(nav).getAllByRole("button");
    expect(places.map((b) => b.textContent)).toEqual(["Components", "Settings", "Help"]);
    // Under the feed: nothing follows the places.
    expect(aside.lastElementChild).toBe(nav);
    expect(aside.querySelector(".feed-list")).not.toBeNull();
  });

  it("reaches the three places with the keyboard, and opens them with Enter", async () => {
    const user = userEvent.setup();
    render(<App />);
    await settle();
    const places = ["open-components", "open-preferences-header", "open-help"].map((id) =>
      screen.getByTestId(id),
    );
    for (const place of places) {
      expect(place.tagName).toBe("BUTTON");
      expect(place).not.toHaveAttribute("tabindex", "-1");
    }
    places[1].focus();
    await user.keyboard("{Enter}");
    await settle();
    expect(document.querySelector(".settings-screen")).not.toBeNull();
    expect(screen.getByTestId("open-preferences-header")).toHaveAttribute("aria-current", "page");
    // The column stays while the settings are open.
    expect(column().querySelector("aside.feed")).not.toBeNull();

    screen.getByTestId("open-help").focus();
    await user.keyboard("{Enter}");
    await settle();
    expect(screen.getByTestId("help-sheet")).toBeInTheDocument();
  });

  it("leaves the settings when a record is chosen in the feed", async () => {
    render(<App />);
    await settle();
    fireEvent.click(screen.getByTestId("open-preferences-header"));
    await settle();
    expect(document.querySelector(".settings-screen")).not.toBeNull();
    fireEvent.click(column().querySelector<HTMLElement>("[data-record]")!);
    await settle();
    expect(document.querySelector(".settings-screen")).toBeNull();
  });
});

describe("the narrow window: the feed is a sheet", () => {
  // jsdom has no matchMedia: the window counts as narrow.
  it("opens from 'Records · N', keeps the focus inside, and gives it back", async () => {
    const user = userEvent.setup();
    render(<App />);
    await settle();
    const opener = screen.getByTestId("open-records");
    expect(opener).toHaveTextContent(/records · 2/i);
    opener.focus();
    await user.click(opener);
    await settle();

    const sheet = screen.getByRole("dialog", { name: "Records" });
    expect(sheet).toHaveAttribute("aria-modal", "true");
    expect(sheet.contains(document.activeElement)).toBe(true);

    // Tab never leaves the sheet, forwards or back.
    for (let i = 0; i < 12; i += 1) {
      await user.tab();
      expect(sheet.contains(document.activeElement)).toBe(true);
    }
    for (let i = 0; i < 12; i += 1) {
      await user.tab({ shift: true });
      expect(sheet.contains(document.activeElement)).toBe(true);
    }

    await user.keyboard("{Escape}");
    await settle();
    expect(screen.queryByRole("dialog", { name: "Records" })).toBeNull();
    expect(opener).toHaveFocus();
  });

  it("closes the sheet when a place of the column is chosen", async () => {
    const user = userEvent.setup();
    render(<App />);
    await settle();
    await user.click(screen.getByTestId("open-records"));
    await settle();
    await user.click(within(screen.getByRole("dialog", { name: "Records" })).getByText("Settings"));
    await settle();
    expect(screen.queryByRole("dialog", { name: "Records" })).toBeNull();
    expect(document.querySelector(".settings-screen")).not.toBeNull();
    // The button of the sheet stays over the settings.
    expect(screen.getByTestId("open-records")).toBeInTheDocument();
  });
});

describe("the widths of the column (CSS)", () => {
  /** The declarations of `selector` inside a block of `@media query` (the last such block that has it). */
  function inMedia(query: string, selector: string): string {
    const head = `@media ${query} {`;
    for (let start = css.lastIndexOf(head); start > -1; start = css.lastIndexOf(head, start - 1)) {
      const block = css.slice(start, css.indexOf("\n}\n", start));
      const at = block.indexOf(`\n  ${selector} {`);
      if (at > -1) return block.slice(at, block.indexOf("}", at));
    }
    throw new Error(`no ${selector} in @media ${query}`);
  }

  it("is 240px from 1100px, 200px from 760px, and a sheet below", () => {
    expect(inMedia("(min-width: 1100px)", ".app-frame")).toMatch(/grid-template-columns: 240px /);
    expect(inMedia("(min-width: 760px)", ".app-frame")).toMatch(/grid-template-columns: 200px /);
    // Below 760px the column has no place of its own: the feed is fixed over the screen.
    expect(css).toMatch(/\.side-host \{\s*display: contents;/);
    expect(inMedia("(max-width: 759px)", ".feed")).toMatch(/position: fixed/);
    expect(inMedia("(max-width: 759px)", ".shell-topbar")).toMatch(/display: flex/);
  });

  it("leaves one column for the record at every width", () => {
    expect(css).toMatch(/\.app-body \.shell \{\s*grid-template-columns: minmax\(0, 1fr\);/);
  });
});
