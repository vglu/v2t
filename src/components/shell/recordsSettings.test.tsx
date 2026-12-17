/**
 * Card 165: "Saved recordings: 1.2 GB", "Delete all saved audio" and "Delete records
 * not in the list" in the settings. The real <App/>; only the Tauri transport is replaced.
 */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import i18n from "i18next";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import App from "../../App";
import { defaultAppSettings } from "../../types/settings";

let invoked: Array<{ cmd: string; args: unknown }> = [];
let sizes: { bytes: number; records: number; withAudio: number } | string = {
  bytes: 1_288_490_189,
  records: 7,
  withAudio: 5,
};
let unlisted: number | string = 3;
let fail: Record<string, string> = {};
let uiLanguage = "auto";

const called = (cmd: string) => invoked.filter((c) => c.cmd === cmd);

beforeEach(() => {
  invoked = [];
  sizes = { bytes: 1_288_490_189, records: 7, withAudio: 5 };
  unlisted = 3;
  fail = {};
  uiLanguage = "auto";
  mockWindows("main");
  mockIPC((cmd, args) => {
    invoked.push({ cmd, args });
    if (fail[cmd]) throw fail[cmd];
    if (cmd === "load_settings") return { ...defaultAppSettings, outputDir: "C:\\Out", uiLanguage };
    if (cmd === "check_dependencies") {
      return { ffmpegFound: true, ytDlpFound: true, whisperCliFound: true, whisperModelReady: true };
    }
    if (cmd === "load_ui_queue_state") return { items: [], disk: {} };
    if (cmd === "list_whisper_models" || cmd === "list_send_consents") return [];
    if (cmd === "default_documents_dir") return "C:\\Docs";
    if (cmd === "records_sizes") {
      if (typeof sizes === "string") throw sizes;
      return sizes;
    }
    if (cmd === "count_unlisted_records") {
      if (typeof unlisted === "string") throw unlisted;
      return unlisted;
    }
    if (cmd === "delete_unlisted_records") return unlisted;
    if (cmd === "delete_all_record_audio") return 5;
    return null;
  });
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  await act(async () => {
    await i18n.changeLanguage("en");
  });
});

const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 30)));

async function openSettings() {
  render(<App />);
  await settle();
  fireEvent.click(screen.getByTestId("open-preferences-header"));
  await settle();
}

const section = () => screen.getByTestId("settings-records");

describe("saved recordings in the settings", () => {
  it("shows the size in the words of the language", async () => {
    await openSettings();
    expect(section()).toHaveTextContent("Saved recordings: 1.2 GB");
    expect(called("records_sizes")).toHaveLength(1);
    cleanup();

    uiLanguage = "ru";
    await openSettings();
    expect(section()).toHaveTextContent(/Сохранённые записи: 1,2\sГБ/);
  });

  it("shows megabytes and kilobytes below a gigabyte, as the record screen does", async () => {
    sizes = { bytes: 52 * 1024 * 1024 + 200_000, records: 1, withAudio: 1 };
    await openSettings();
    expect(section()).toHaveTextContent("Saved recordings: 52 MB");
    cleanup();

    sizes = { bytes: 0, records: 0, withAudio: 0 };
    await openSettings();
    expect(section()).toHaveTextContent("Saved recordings: 0 kB");
  });

  it("says so when the records could not be opened, and offers nothing to delete", async () => {
    sizes = "records-unavailable: Saved records could not be opened.";
    await openSettings();
    expect(section()).toHaveTextContent("Saved records could not be opened.");
    expect(screen.queryByRole("button", { name: "Delete all saved audio" })).toBeNull();
  });
});

describe("Delete all saved audio", () => {
  const ask = () => fireEvent.click(screen.getByRole("button", { name: "Delete all saved audio" }));

  it("asks first; Cancel deletes nothing", async () => {
    await openSettings();
    ask();
    expect(within(screen.getByRole("dialog")).getByText(/Their texts and edits stay/)).toBeInTheDocument();
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Cancel" }));
    await settle();

    expect(screen.queryByRole("dialog")).toBeNull();
    expect(called("delete_all_record_audio")).toEqual([]);
  });

  it("deletes after the yes and shows the new size", async () => {
    await openSettings();
    ask();
    sizes = { bytes: 40 * 1024, records: 7, withAudio: 0 };
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Delete audio" }));
    await settle();

    expect(called("delete_all_record_audio")).toHaveLength(1);
    expect(section()).toHaveTextContent("Saved audio deleted.");
    expect(section()).toHaveTextContent("Saved recordings: 40 kB");
    expect(called("delete_unlisted_records")).toEqual([]);
    expect(called("delete_record")).toEqual([]);
  });

  it("says that it failed", async () => {
    fail.delete_all_record_audio = "delete audio: in use";
    await openSettings();
    ask();
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Delete audio" }));
    await settle();
    expect(section()).toHaveTextContent("Could not delete. Try again.");
  });
});

describe("Delete records not in the list", () => {
  const ask = async () => {
    fireEvent.click(screen.getByRole("button", { name: "Delete records not in the list" }));
    await settle();
  };

  it("asks once, with the number of records, and deletes only after the yes", async () => {
    await openSettings();
    await ask();

    const box = within(screen.getByRole("dialog"));
    expect(box.getByText(/Records not in the list: 3\./)).toBeInTheDocument();
    expect(box.getByText(/The files in the result folder stay\./)).toBeInTheDocument();
    expect(called("delete_unlisted_records")).toEqual([]);

    fireEvent.click(box.getByRole("button", { name: "Delete records" }));
    await settle();

    expect(called("delete_unlisted_records")).toHaveLength(1);
    expect(called("count_unlisted_records")).toHaveLength(1);
    expect(section()).toHaveTextContent("Records deleted: 3.");
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("Cancel deletes nothing", async () => {
    await openSettings();
    await ask();
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Cancel" }));
    await settle();
    expect(called("delete_unlisted_records")).toEqual([]);
  });

  it("with none to delete asks nothing and deletes nothing", async () => {
    unlisted = 0;
    await openSettings();
    await ask();

    expect(screen.queryByRole("dialog")).toBeNull();
    expect(section()).toHaveTextContent("Every saved record has its row in the list. Nothing to delete.");
    expect(called("delete_unlisted_records")).toEqual([]);
  });

  it("a queue that could not be read whole deletes nothing and says why", async () => {
    unlisted = "records-queue-unreadable: 2 stored queue rows cannot be read; nothing was deleted";
    await openSettings();
    await ask();

    expect(screen.queryByRole("dialog")).toBeNull();
    expect(section()).toHaveTextContent("Some rows of the list could not be read, so nothing was deleted.");
    expect(called("delete_unlisted_records")).toEqual([]);
  });

  it("is said in Russian with the words of the card", async () => {
    uiLanguage = "ru";
    await openSettings();
    fireEvent.click(screen.getByRole("button", { name: "Удалить записи, которых нет в списке" }));
    await settle();
    expect(within(screen.getByRole("dialog")).getByText(/Записей, которых нет в списке: 3\./)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Удалить весь сохранённый звук" })).toBeInTheDocument();
  });
});
