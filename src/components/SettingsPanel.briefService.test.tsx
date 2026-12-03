// Card 83: the service that writes a Brief is chosen in the Brief section.
import { act, fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { SettingsPanel } from "./SettingsPanel";
import { briefServiceReady, isLocalAddress, isPlainHttpExternal } from "../lib/briefService";
import { defaultAppSettings, type AppSettings } from "../types/settings";
import en from "../locales/en/settings.json";
import ru from "../locales/ru/settings.json";
import uk from "../locales/uk/settings.json";

vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: vi.fn().mockResolvedValue(null),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn().mockResolvedValue(() => {}),
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn().mockResolvedValue(null),
}));

function show(patch: Partial<AppSettings>) {
  const onChange = vi.fn();
  const settings: AppSettings = { ...defaultAppSettings, ...patch };
  render(
    <SettingsPanel
      settings={settings}
      onChange={onChange}
      onSave={vi.fn()}
      apiInfo={null}
      onApplyApiSettings={vi.fn()}
      onRegenerateApiToken={vi.fn()}
      onPersistChange={vi.fn().mockResolvedValue(undefined)}
      onChangeAfterWait={vi.fn()}
      onLanguageChange={vi.fn()}
      saving={false}
    />,
  );
  return { onChange, settings };
}

const openAi: Partial<AppSettings> = {
  briefProvider: "openaiCompatible",
  briefBaseUrl: "http://127.0.0.1:11434/v1",
  briefOpenaiModel: "small-model",
};

describe("SettingsPanel — Brief service", () => {
  it("offers the choice and shows address, model and key only for the OpenAI-compatible one", () => {
    const { onChange, settings } = show({ briefProvider: "none" });
    expect(screen.queryByTestId("brief-api-key")).toBeNull();
    fireEvent.change(screen.getByTestId("brief-provider"), {
      target: { value: "openaiCompatible" },
    });
    expect(onChange).toHaveBeenLastCalledWith({ ...settings, briefProvider: "openaiCompatible" });
  });

  it("hides the key and marks an address on this computer", () => {
    show({ ...openAi, briefApiKey: "sk-made-up" });
    expect(screen.getByTestId("brief-api-key")).toHaveAttribute("type", "password");
    expect(screen.getByTestId("brief-address-note")).toHaveTextContent(
      "does not leave this computer",
    );
  });

  it("marks any other address as external", () => {
    show({ ...openAi, briefBaseUrl: "http://192.168.1.10:11434/v1" });
    expect(screen.getByTestId("brief-address-note")).toHaveTextContent("sent to");
  });

  it("warns that the key goes unencrypted over http to another computer", () => {
    show({ ...openAi, briefBaseUrl: "http://192.168.1.10:11434/v1", briefApiKey: "sk-made-up" });
    expect(screen.getByTestId("brief-plain-http-note")).toHaveTextContent("without encryption");
  });

  it.each([
    ["https://api.openai.com/v1", "sk-made-up"],
    ["http://127.0.0.1:11434/v1", "sk-made-up"],
    ["http://192.168.1.10:11434/v1", ""],
  ])("gives no encryption warning for %s with key '%s'", (briefBaseUrl, briefApiKey) => {
    show({ ...openAi, briefBaseUrl, briefApiKey });
    expect(screen.queryByTestId("brief-plain-http-note")).toBeNull();
  });

  it("knows which addresses carry the key unencrypted", () => {
    for (const plain of ["http://api.example.com/v1", " HTTP://10.0.0.2/v1", "http://0.0.0.0/v1"]) {
      expect(isPlainHttpExternal(plain), plain).toBe(true);
    }
    for (const other of [
      "https://api.example.com/v1",
      "http://localhost:1/v1",
      "http://127.0.0.1/v1",
      "http://[::1]:2/v1",
      "",
      "nonsense",
    ]) {
      expect(isPlainHttpExternal(other), other).toBe(false);
    }
  });

  it("fills in the Ollama address from the preset", () => {
    const { onChange, settings } = show({ briefProvider: "openaiCompatible", briefBaseUrl: "" });
    fireEvent.click(screen.getByTestId("brief-preset-ollama"));
    expect(onChange).toHaveBeenLastCalledWith({
      ...settings,
      briefBaseUrl: "http://127.0.0.1:11434/v1",
    });
  });

  it("takes the size of a transcript part", () => {
    const { onChange, settings } = show(openAi);
    fireEvent.change(screen.getByTestId("brief-part-chars"), { target: { value: "20000" } });
    expect(onChange).toHaveBeenLastCalledWith({ ...settings, briefPartChars: 20000 });
  });

  it("asks the backend to check the service with the settings on screen", async () => {
    vi.mocked(invoke).mockImplementation(async (command) =>
      command === "check_brief_service" ? { local: true } : null,
    );
    const { settings } = show(openAi);
    await act(async () => {
      fireEvent.click(screen.getByTestId("brief-check"));
    });
    expect(invoke).toHaveBeenCalledWith("check_brief_service", { settings });
    expect(screen.getByTestId("brief-check-result")).toHaveTextContent("answers");
  });

  it("knows which addresses stay on the computer", () => {
    for (const local of ["http://127.0.0.1:1/v1", "http://localhost/v1", "http://[::1]:2/v1"]) {
      expect(isLocalAddress(local)).toBe(true);
    }
    for (const other of ["http://192.168.0.2/v1", "https://api.openai.com/v1", "", "nonsense"]) {
      expect(isLocalAddress(other)).toBe(false);
    }
  });

  it("is ready when the chosen service has what it needs", () => {
    const ready = (patch: Partial<AppSettings>) =>
      briefServiceReady({ ...defaultAppSettings, ...patch });
    expect(ready({ briefProvider: "none", geminiApiKey: "k" })).toBe(false);
    expect(ready({ briefProvider: "gemini", geminiApiKey: "" })).toBe(false);
    expect(ready({ briefProvider: "gemini", geminiApiKey: "k" })).toBe(true);
    expect(ready({ ...openAi, briefApiKey: "" })).toBe(true);
    expect(ready({ ...openAi, briefOpenaiModel: " " })).toBe(false);
  });

  it("has the labels in every language of the screen", () => {
    for (const locale of [en, ru, uk]) {
      const brief = (locale as unknown as { brief: Record<string, string> }).brief;
      for (const key of [
        "provider_label",
        "provider_none",
        "provider_gemini",
        "provider_openai",
        "address_label",
        "openai_model_label",
        "key_label",
        "key_hint",
        "address_local",
        "address_external",
        "key_plain_http",
        "preset_ollama",
        "check",
        "check_ok",
      ]) {
        expect(brief[key], key).toBeTruthy();
      }
    }
  });
});
