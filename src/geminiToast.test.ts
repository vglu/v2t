/** Card 131: the notice about a replaced Gemini model is a translated text, not an English literal. */
import { describe, expect, it } from "vitest";
import app from "./App.tsx?raw";
import en from "./locales/en/common.json";
import ru from "./locales/ru/common.json";
import uk from "./locales/uk/common.json";

describe("the notice about a replaced Gemini model", () => {
  it("is not written in the code", () => {
    expect(app).not.toMatch(/is deprecated/);
    expect(app).not.toMatch(/Settings → Vision/);
    expect(app).toMatch(/toast\.gemini_model_replaced/);
  });

  it("names the section the model is in", () => {
    const text = (c: { toast: Record<string, string> }) => c.toast.gemini_model_replaced ?? "";
    expect(text(en)).toContain("Pictures and documents");
    expect(text(ru)).toContain("Картинки и документы");
    expect(text(uk)).toContain("Картинки та документи");
    for (const c of [en, ru, uk]) expect(text(c)).toMatch(/\{\{old\}\}[\s\S]*\{\{new\}\}/);
  });
});
