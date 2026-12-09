// Card 83, moved by card 110 from the test of the old settings window: the rules
// about the address and the readiness of the service that writes a Brief.
import { describe, expect, it } from "vitest";
import { briefServiceReady, isLocalAddress, isPlainHttpExternal } from "./briefService";
import { defaultAppSettings, type AppSettings } from "../types/settings";
import en from "../locales/en/settings.json";
import ru from "../locales/ru/settings.json";
import uk from "../locales/uk/settings.json";

const openAi: Partial<AppSettings> = {
  briefProvider: "openaiCompatible",
  briefBaseUrl: "http://127.0.0.1:11434/v1",
  briefOpenaiModel: "small-model",
};

describe("the address of the Brief service", () => {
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

  it("has the notes of the service in every language of the screen", () => {
    for (const locale of [en, ru, uk]) {
      const brief = (locale as unknown as { brief: Record<string, string> }).brief;
      for (const key of ["address_local", "address_external", "key_plain_http"]) {
        expect(brief[key], key).toBeTruthy();
      }
    }
  });
});
