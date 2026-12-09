/**
 * Function 99 (card 110, round 2): the video card the app found stands beside the
 * "Acceleration" field, in plain words, so a person knows whether the fast mode
 * is worth choosing. The old window said it; the new screen must too.
 */
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import App from "../../App";
import en from "../../locales/en/settings.json";
import { defaultAppSettings } from "../../types/settings";

type Gpu = { kind: string; names: string[] } | null;

function mockBackend(gpu: Gpu) {
  const file = { ...defaultAppSettings, outputDir: "C:\\Out", transcriptionMode: "localWhisper" };
  mockWindows("main");
  mockIPC((cmd) => {
    if (cmd === "load_settings") return structuredClone(file);
    if (cmd === "check_dependencies") {
      return { ffmpegFound: true, ytDlpFound: true, whisperCliFound: true, whisperModelReady: true };
    }
    if (cmd === "load_ui_queue_state") return { items: [], disk: {} };
    if (cmd === "list_whisper_models") return [];
    if (cmd === "list_send_consents") return [];
    if (cmd === "default_documents_dir") return "C:\\Docs";
    if (cmd === "detect_gpu") {
      if (gpu === null) throw new Error("no gpu probe");
      return gpu;
    }
    return null;
  });
}

async function settle() {
  await act(async () => {
    await new Promise((r) => setTimeout(r, 30));
  });
}

async function openAcceleration(gpu: Gpu): Promise<HTMLElement> {
  mockBackend(gpu);
  render(<App />);
  await settle();
  fireEvent.click(screen.getByTestId("open-preferences-header"));
  await settle();
  fireEvent.click(screen.getByTestId("settings-advanced-toggle"));
  await settle();
  const box = document.querySelector<HTMLElement>('[data-setting="whisperAcceleration"]');
  if (!box) throw new Error("no acceleration field");
  return box;
}

beforeEach(() => {
  localStorage.clear();
  vi.spyOn(window.navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Windows NT 10.0)");
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  vi.restoreAllMocks();
});

describe("function 99: the video card beside the acceleration field", () => {
  it("names an NVIDIA card and says Auto will use it", async () => {
    const box = await openAcceleration({ kind: "nvidia", names: ["NVIDIA GeForce RTX 4070"] });
    expect(box).toHaveTextContent("NVIDIA GeForce RTX 4070");
    expect(box).toHaveTextContent(/Auto/);
    expect(box.textContent).not.toContain("undefined");
    expect(en.screen.gpu.nvidia).toContain("{{name}}");
  });

  it("names another card and says Auto stays on the processor", async () => {
    const box = await openAcceleration({ kind: "amd", names: ["AMD Radeon RX 7800"] });
    expect(box).toHaveTextContent("AMD Radeon RX 7800");
    expect(box).toHaveTextContent(/processor/);
  });

  it("says so when there is no separate card", async () => {
    const box = await openAcceleration({ kind: "none", names: [] });
    expect(box).toHaveTextContent(en.screen.gpu.none);
  });

  it("says nothing when the probe fails", async () => {
    const box = await openAcceleration(null);
    expect(box.textContent).not.toContain(en.screen.gpu.none);
    expect(box.textContent).not.toMatch(/Video card/i);
  });
});
