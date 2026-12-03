// Card 46, part B: the folders REST may use are edited in the REST section.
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

describe("SettingsPanel — folders REST may use", () => {
  it("shows the list and keeps what is typed, one folder per line", () => {
    const onChange = vi.fn();
    const apiServer = {
      enabled: true,
      port: 8788,
      bearerToken: "t",
      allowedFolders: ["D:\\media"],
    };
    const settings: AppSettings = { ...defaultAppSettings, apiServer };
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

    const field = screen.getByTestId("api-server-allowed-folders") as HTMLTextAreaElement;
    expect(field.value).toBe("D:\\media");
    fireEvent.change(field, { target: { value: "D:\\media\n" } });

    expect(onChange).toHaveBeenLastCalledWith({
      ...settings,
      apiServer: { ...apiServer, allowedFolders: ["D:\\media", ""] },
    });
  });

  it("has a label and a hint in every language", () => {
    for (const locale of [en, ru, uk]) {
      const rest = (locale as unknown as { rest: Record<string, string> }).rest;
      expect(rest.allowed_folders_label).toBeTruthy();
      expect(rest.allowed_folders_hint).toBeTruthy();
    }
  });
});
