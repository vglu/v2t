/**
 * Card 118: the "Licenses" section of the settings. It works without the network and without the
 * backend: the data is built into the program (the components manifest, licenses/notices.json and
 * the license texts).
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import manifest from "../../../src-tauri/components.manifest.json";
import notices from "../../../licenses/notices.json";
import en from "../../locales/en/settings.json";
import { licenseEntries } from "../../lib/licenses";
import { LicensesSection } from "./LicensesSection";

const openUrl = vi.fn((_url: string) => Promise.resolve());
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: (url: string) => openUrl(url) }));
const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...a: unknown[]) => invoke(...a) }));

afterEach(() => {
  cleanup();
  openUrl.mockClear();
  invoke.mockClear();
});

describe("licenseEntries", () => {
  it("lists every component of the manifest, then the bundled notices, with their texts", () => {
    const list = licenseEntries();
    const names = list.map((e) => e.name);
    for (const c of manifest.components) expect(names).toContain(c.name);
    for (const n of notices.notices) expect(names).toContain(n.name);
    const ytdlp = list.find((e) => e.name === "yt-dlp")!;
    expect(ytdlp.version).toBe(manifest.components[0].version);
    expect(ytdlp.license).toBe("GPL-3.0-or-later");
    expect(ytdlp.sourceUrl).toMatch(/^https:\/\/github\.com\/yt-dlp\/yt-dlp\//);
    const fonts = list.find((e) => e.name === "noto-sans")!;
    expect(fonts.text).toMatch(/SIL OPEN FONT LICENSE/i);
    for (const e of list) expect(e.text, e.name).toBeTruthy();
  });

  it("names whisper-cli once though the manifest has a build per platform, and the Vulkan build apart", () => {
    const list = licenseEntries();
    expect(list.filter((e) => e.name === "whisper-cli")).toHaveLength(1);
    const cli = list.find((e) => e.name === "whisper-cli")!;
    expect(cli.license).toBe("MIT");
    expect(cli.text).toMatch(/Permission is hereby granted, free of charge/);
    const vulkan = list.find((e) => e.name === "whisper-cli-vulkan")!;
    expect(vulkan.title).toMatch(/Vulkan/);
    expect(vulkan.text).toMatch(/Vulkan-Headers/);
  });
});

describe("LicensesSection", () => {
  it("folds, and opened shows every entry with version, license and source address, without the backend", () => {
    render(<LicensesSection />);
    const toggle = screen.getByText(en.licenses.title);
    fireEvent.click(toggle);
    const section = screen.getByTestId("settings-licenses");
    for (const e of licenseEntries()) {
      const row = within(section).getByTestId(`license-${e.name}`);
      expect(row).toHaveTextContent(e.title);
      expect(row).toHaveTextContent(e.license);
      if (e.version !== "unknown") expect(row).toHaveTextContent(e.version);
      expect(row).toHaveTextContent(e.sourceUrl);
    }
    expect(invoke).not.toHaveBeenCalled();
  });

  it("the license text is in a block that opens", () => {
    render(<LicensesSection />);
    fireEvent.click(screen.getByText(en.licenses.title));
    const row = screen.getByTestId("license-noto-sans");
    const details = row.querySelector("details")!;
    expect(details.open).toBe(false);
    expect(within(row).getByText(en.licenses.text_show)).toBeInTheDocument();
    expect(row.querySelector("pre")?.textContent).toMatch(/SIL OPEN FONT LICENSE/i);
  });

  it("the source address opens through the opener, only https", async () => {
    render(<LicensesSection />);
    fireEvent.click(screen.getByText(en.licenses.title));
    const row = screen.getByTestId("license-deno");
    fireEvent.click(within(row).getByRole("button", { name: /deno/i }));
    await waitFor(() => expect(openUrl).toHaveBeenCalledTimes(1));
    expect(openUrl.mock.calls[0][0]).toMatch(/^https:\/\/github\.com\/denoland\/deno\//);
  });

  it("a failed open says so and keeps the address in sight", async () => {
    openUrl.mockImplementationOnce(() => Promise.reject(new Error("no browser")));
    render(<LicensesSection />);
    fireEvent.click(screen.getByText(en.licenses.title));
    fireEvent.click(within(screen.getByTestId("license-deno")).getByRole("button", { name: /deno/i }));
    expect(await screen.findByRole("alert")).toHaveTextContent("no browser");
  });
});
