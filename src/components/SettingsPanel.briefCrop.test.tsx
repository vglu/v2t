// Card 48: cutting the participants panel off Brief screenshots is a setting.
import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { SettingsPanel } from "./SettingsPanel";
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

describe("SettingsPanel — participants panel crop", () => {
  it("is on by default and can be turned off", () => {
    const onChange = vi.fn();
    const settings: AppSettings = { ...defaultAppSettings };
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

    const box = screen.getByTestId("brief-crop-participant-panel") as HTMLInputElement;
    expect(box.checked).toBe(true);
    fireEvent.click(box);

    expect(onChange).toHaveBeenLastCalledWith({
      ...settings,
      briefCropParticipantPanel: false,
    });
  });

  it("has a label in every language of the screen", () => {
    for (const locale of [en, ru, uk]) {
      const brief = (locale as unknown as { brief: Record<string, string> }).brief;
      expect(brief.crop_panel_label).toBeTruthy();
    }
  });
});
